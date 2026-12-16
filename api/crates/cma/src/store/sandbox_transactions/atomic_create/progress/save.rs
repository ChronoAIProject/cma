use super::*;
use crate::store::sandbox_mongo::{
    commit_transaction, is_transient, start_transaction, transient_retry_delay, CommitOutcome,
    TRANSACTION_ATTEMPTS,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::released_runtime::ReleasedLane;
use mongodb::ClientSession;
use std::future::Future;

impl MongoSandboxStore {
    /// Publish a provider observation while retaining the original create lease.
    pub(crate) async fn save_cold_create_progress(
        &self,
        ctx: &OperationContext,
        expected_revision: u64,
        next: &Sandbox,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        self.write_cold_create_progress(ctx, expected_revision, next, None, None)
            .await
    }

    /// Bind the initial Home to the observed release in the same transaction
    /// as the numbered Create write.
    pub(crate) async fn save_cold_create_progress_against_release(
        &self,
        ctx: &OperationContext,
        expected_revision: u64,
        next: &Sandbox,
        release: &layer3_adapter::ReleasedRuntime,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        self.write_cold_create_progress(ctx, expected_revision, next, Some(release), None)
            .await
    }

    pub(crate) async fn save_dispatched_home(
        &self,
        ctx: &OperationContext,
        expected_revision: u64,
        next: &Sandbox,
        ack: Option<&layer3_adapter::HomeProvisionReceipt>,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        let home = next
            .lifecycle
            .home
            .as_deref()
            .and_then(SandboxHome::attachment)
            .ok_or(SandboxStoreError::Conflict)?;
        let plain = cold_home_dispatch(ctx, &home.request)?;
        let single = single_home_dispatch(plain.clone());
        let (filter, encoded) = if let Some(ack) = ack {
            if !ack.matches_original(&home.request, &ctx.lease.op_id) || ack.home() != &home {
                return Err(SandboxStoreError::Conflict);
            }
            let ack = serialize_to_document(ack)
                .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?;
            (
                doc! { HOME_DISPATCH:single,"$or":[{HOME_ACK:{"$exists":false}},{HOME_ACK:&ack}]},
                Some(ack),
            )
        } else {
            (
                doc! { HOME_DISPATCH:{"$in":[plain,single]},HOME_ACK:{"$exists":false}},
                None,
            )
        };
        let result = self
            .write_cold_create_progress(ctx, expected_revision, next, None, Some((filter, encoded)))
            .await;
        if !matches!(result, Ok(TransitionOutcome::Applied)) {
            if let Some(ack) = ack {
                if self.retain_home_ack(ctx, next.owner.as_str(), ack).await?
                    == TransitionOutcome::Superseded
                {
                    return Ok(TransitionOutcome::Superseded);
                }
            }
        }
        result
    }

    async fn write_cold_create_progress(
        &self,
        ctx: &OperationContext,
        expected_revision: u64,
        next: &Sandbox,
        release: Option<&layer3_adapter::ReleasedRuntime>,
        dispatch: Option<(Document, Option<Document>)>,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        let markers = cold_allocation_dispatch_forms(ctx)?;
        if ctx.lease.phase != OpExecPhase::Executing
            || next.id != ctx.sandbox_id
            || next.status != SandboxStatus::Provisioning
            || expected_revision.checked_add(1) != Some(next.revision)
            || next.runtime.as_ref().is_some_and(|binding| {
                binding.provision_generation != Some(ctx.runtime_generation)
                    || !binding.valid_boot_id()
            })
        {
            return Err(SandboxStoreError::InvalidTransaction(
                "invalid cold create progress",
            ));
        }
        next.validate()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let authority = sandbox_phase_filter("provisioning", ctx, OpExecPhase::Executing, true)?;
        let revision =
            signed(expected_revision, "Sandbox revision").map_err(SandboxStoreError::Corrupt)?;
        let mut predicates = vec![
            authority,
            doc! {"$expr": {"$and": [
                {"$eq": ["$revision", revision]},
                {"$eq": ["$owner", {"$literal": next.owner.as_str()}]},
                {"$in": ["$op_create_allocation_dispatch", {"$literal": markers}]},
                {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
                {"$in": [{"$type": "$record.runtime"}, ["missing", "null"]]},
            ]}},
        ];
        if release.is_some() {
            predicates.push(doc! {"$expr": {"$in": [
                {"$type": "$record.lifecycle.home"}, ["missing", "null"],
            ]}});
        }
        let mut fields = crate::store::sandboxes::sandbox_replacement_fields(next)?;
        if let Some((guard, ack)) = dispatch {
            predicates.push(guard);
            if let Some(ack) = ack {
                fields.insert(HOME_ACK, ack);
            }
        }
        let predicate = doc! {"$and": predicates};
        let mut driver = MongoColdCreateProgressDriver {
            store: self,
            ctx,
            release: release.filter(|_| self.released_lanes.is_some()),
            next,
            revision,
            predicate,
            fields,
        };
        run_transactional_cold_create_progress(&mut driver).await
    }
}

enum ProgressApplyError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

trait ColdCreateProgressDriver: Send {
    type Session: Send;

    fn start(
        &mut self,
    ) -> impl Future<Output = Result<Self::Session, mongodb::error::Error>> + Send;

    fn apply(
        &mut self,
        session: &mut Self::Session,
    ) -> impl Future<Output = Result<TransitionOutcome, ProgressApplyError>> + Send;

    fn abort_refusal(
        &mut self,
        session: &mut Self::Session,
    ) -> impl Future<Output = Result<(), mongodb::error::Error>> + Send;

    fn abort_best_effort(&mut self, session: &mut Self::Session)
        -> impl Future<Output = ()> + Send;

    fn commit(&mut self, session: &mut Self::Session)
        -> impl Future<Output = CommitOutcome> + Send;
}

struct MongoColdCreateProgressDriver<'a> {
    store: &'a MongoSandboxStore,
    ctx: &'a OperationContext,
    release: Option<&'a layer3_adapter::ReleasedRuntime>,
    next: &'a Sandbox,
    revision: i64,
    predicate: Document,
    fields: Document,
}

impl ColdCreateProgressDriver for MongoColdCreateProgressDriver<'_> {
    type Session = ClientSession;

    async fn start(&mut self) -> Result<Self::Session, mongodb::error::Error> {
        let mut session = self.store.client.start_session().await?;
        start_transaction(&mut session).await?;
        Ok(session)
    }

    async fn apply(
        &mut self,
        session: &mut Self::Session,
    ) -> Result<TransitionOutcome, ProgressApplyError> {
        if let Some(release) = self.release {
            self.store
                .fence_released_admission(release, ReleasedLane::Agent, session)
                .await
                .map_err(ProgressApplyError::Domain)?;
        }
        let before = self
            .store
            .sandboxes
            .find_one(doc! {"_id": self.next.id.as_str(), "revision": self.revision})
            .session(&mut *session)
            .await
            .map_err(ProgressApplyError::Driver)?;
        let outcome = transition_with_fence_where(
            &self.store.sandboxes,
            session,
            self.ctx.sandbox_id.as_str(),
            self.ctx.lease.op_fence,
            "provisioning",
            self.predicate.clone(),
            doc! {"$set": self.fields.clone()},
        )
        .await
        .map_err(|error| match error {
            GuardedWriteError::Mongo(error) => ProgressApplyError::Driver(error),
            GuardedWriteError::Invalid(message) => {
                ProgressApplyError::Domain(SandboxStoreError::Corrupt(message))
            }
        })?;
        if outcome == TransitionOutcome::Applied {
            let before = before
                .as_ref()
                .ok_or(ProgressApplyError::Domain(SandboxStoreError::Conflict))?;
            let before = crate::store::sandboxes::read_sandbox(before)
                .map_err(ProgressApplyError::Domain)?;
            Box::pin(crate::store::sandbox_usage::save::record_saved(
                self.store,
                session,
                self.next,
                before.revision,
            ))
            .await
            .map_err(|error| match error {
                crate::store::sandbox_events::TransactionEventError::Domain(error) => {
                    ProgressApplyError::Domain(error)
                }
                crate::store::sandbox_events::TransactionEventError::Driver(error) => {
                    ProgressApplyError::Driver(error)
                }
            })?;
        }
        Ok(outcome)
    }

    async fn abort_refusal(
        &mut self,
        session: &mut Self::Session,
    ) -> Result<(), mongodb::error::Error> {
        session.abort_guarded().await
    }

    async fn abort_best_effort(&mut self, session: &mut Self::Session) {
        let _ = session.abort_guarded().await;
    }

    async fn commit(&mut self, session: &mut Self::Session) -> CommitOutcome {
        commit_transaction(session).await
    }
}

async fn run_transactional_cold_create_progress<D: ColdCreateProgressDriver>(
    driver: &mut D,
) -> Result<TransitionOutcome, SandboxStoreError> {
    let unavailable =
        |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
    let unresolved =
        || SandboxStoreError::Unavailable("Create Home reservation commit unresolved".into());
    for attempt in 0..TRANSACTION_ATTEMPTS {
        if attempt > 0 {
            tokio::time::sleep(transient_retry_delay(attempt)).await;
        }
        let mut session = match driver.start().await {
            Ok(session) => session,
            Err(error) if is_transient(&error) && attempt + 1 < TRANSACTION_ATTEMPTS => continue,
            Err(error) => return Err(unavailable(error)),
        };
        let error = match driver.apply(&mut session).await {
            Ok(TransitionOutcome::Applied) => match driver.commit(&mut session).await {
                CommitOutcome::Committed => return Ok(TransitionOutcome::Applied),
                CommitOutcome::Retry(_) => {
                    if attempt + 1 == TRANSACTION_ATTEMPTS {
                        return Err(unresolved());
                    }
                    continue;
                }
                CommitOutcome::Failed(_) | CommitOutcome::Unknown(_) => return Err(unresolved()),
            },
            Ok(outcome) => {
                driver
                    .abort_refusal(&mut session)
                    .await
                    .map_err(unavailable)?;
                return Ok(outcome);
            }
            Err(ProgressApplyError::Driver(error)) if is_transient(&error) => {
                driver.abort_best_effort(&mut session).await;
                error
            }
            Err(ProgressApplyError::Driver(error)) => {
                driver.abort_best_effort(&mut session).await;
                return Err(unavailable(error));
            }
            Err(ProgressApplyError::Domain(error)) => {
                driver
                    .abort_refusal(&mut session)
                    .await
                    .map_err(unavailable)?;
                return Err(error);
            }
        };
        if attempt + 1 == TRANSACTION_ATTEMPTS {
            return Err(unavailable(error));
        }
    }
    unreachable!("cold create progress has a nonzero transaction attempt limit")
}

#[cfg(test)]
#[path = "save_tests.rs"]
mod tests;
