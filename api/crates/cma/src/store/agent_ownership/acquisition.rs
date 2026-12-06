use super::renewal_diagnostics::RenewalDiagnostic;
use super::*;
use crate::store::member_write_diagnostics::MemberWrite;
use crate::store::transaction_terminal::{
    with_member_permit, AdmittedTransaction, GuardedTerminal as _,
};
use crate::telemetry::work::lifecycle::{record_cas, CasOutcome, CasWorker};
use layer2_core::{
    agent_ownership::{AgentPlacementTarget, ParentPlacement, STORE_DEADLINE_MS},
    sandbox_shard_id,
};
use mongodb::options::ReturnDocument;
use std::time::Duration;
use tokio::time::Instant;

enum Change<'a> {
    Acquire(&'a AgentPlacementTarget, &'a str, &'a dyn ParentPlacement),
    Renew(RenewalDiagnostic<'a>),
    Release(&'a OwnershipToken),
}

impl<'a> Change<'a> {
    fn renewal(&mut self) -> Option<&mut RenewalDiagnostic<'a>> {
        match self {
            Self::Renew(diagnostic) => Some(diagnostic),
            _ => None,
        }
    }

    fn phase(&mut self, phase: &'static str) {
        if let Some(diagnostic) = self.renewal() {
            diagnostic.phase(phase);
        }
    }

    fn driver_error(&mut self, error: &mongodb::error::Error) {
        if let Some(diagnostic) = self.renewal() {
            diagnostic.driver_error(error);
        }
    }
}

enum AttemptError {
    Domain(OwnershipError),
    Driver(mongodb::error::Error),
}

enum AttemptOutcome {
    Finished(Option<OwnershipLease>),
    Retry(mongodb::error::Error),
}

impl From<OwnershipError> for AttemptError {
    fn from(error: OwnershipError) -> Self {
        Self::Domain(error)
    }
}

impl From<mongodb::error::Error> for AttemptError {
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

impl MongoAgentOwnership {
    pub(super) async fn acquire_owner(
        &self,
        target: &AgentPlacementTarget,
        instance: &str,
        placement: &dyn ParentPlacement,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        self.ensure_owner_row(&target.agent_id).await?;
        self.change(Change::Acquire(target, instance, placement))
            .await
    }

    async fn ensure_owner_row(&self, id: &AgentId) -> Result<(), OwnershipError> {
        // Seed once, outside the transaction. Duplicate concurrent inserts do
        // not grant authority. This row and its epoch are never TTL-deleted.
        if let Err(error) = self.owners.update_one(doc! {"_id": id.as_str()}, doc! {
            "$setOnInsert": {
                "document_schema_version": 1_i64, "protocol": i64::from(PROTOCOL_VERSION),
                "epoch": 0_i64, "instance_id": mongodb::bson::Bson::Null,
                "expires_at": mongodb::bson::DateTime::from_millis(0), "effect_revision": 0_i64,
            },
        }).upsert(true).await {
            if !is_duplicate_key(&error) {
                return Err(unavailable(error));
            }
        }
        Ok(())
    }

    pub(super) async fn reconcile_owner_acquisition(
        &self,
        id: &AgentId,
        instance: &str,
    ) -> Result<Option<OwnershipToken>, OwnershipError> {
        self.ensure_owner_row(id).await?;
        // This majority write conflicts with an outstanding acquisition on
        // the same row. A read alone may precede that transaction's commit.
        let row = self
            .owners
            .find_one_and_update(
                doc! {"_id": id.as_str(), "protocol": i64::from(PROTOCOL_VERSION)},
                doc! {"$inc": {"effect_revision": 1_i64}},
            )
            .return_document(ReturnDocument::After)
            .await
            .map_err(unavailable)?
            .ok_or(OwnershipError::IncompatibleProtocol)?;
        super::super::sandbox_mongo::require_version(&row).map_err(invalid)?;
        if row.get_str("instance_id").ok() == Some(instance) {
            Ok(Some(owner_from(&row)?.token))
        } else {
            Ok(None)
        }
    }

    pub(super) async fn renew_owner(
        &self,
        token: &OwnershipToken,
    ) -> Result<OwnershipLease, OwnershipError> {
        self.change(Change::Renew(RenewalDiagnostic::new(token)))
            .await?
            .ok_or(OwnershipError::Stale)
    }

    pub(super) async fn release_owner(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        self.change(Change::Release(token)).await.map(|_| ())
    }

    async fn change(
        &self,
        mut change: Change<'_>,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        let mut last_conflict = None;
        let started = Instant::now();
        let deadline = started + Duration::from_millis(STORE_DEADLINE_MS);
        if let Some(diagnostic) = change.renewal() {
            if self.uses_member_admission(&diagnostic.token().instance_id) {
                diagnostic.observe_admission(started, deadline);
            }
        }
        let result = tokio::time::timeout_at(
            deadline,
            self.change_with_retry(&mut change, &mut last_conflict, deadline),
        )
        .await;
        if let Some(diagnostic) = change.renewal() {
            let outcome = match &result {
                Ok(Ok(Some(_))) => None,
                Ok(Ok(None) | Err(OwnershipError::Stale)) => Some("stale"),
                Ok(Err(OwnershipError::IncompatibleProtocol)) => Some("incompatible_protocol"),
                Ok(Err(OwnershipError::Invalid(_))) => Some("invalid_record"),
                Ok(Err(OwnershipError::Unavailable(_))) => Some("store_unavailable"),
                Err(_) => Some("transaction_deadline"),
            };
            diagnostic.finish(outcome);
        }
        match result {
            Ok(result) => result,
            Err(_) => Err(unavailable(match last_conflict {
                Some(error) => format!(
                    "Agent ownership transaction exceeded its deadline after a known abort: {error}"
                ),
                None => "Agent ownership transaction exceeded its deadline".into(),
            })),
        }
    }

    async fn change_with_retry(
        &self,
        change: &mut Change<'_>,
        last_conflict: &mut Option<String>,
        deadline: Instant,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        let mut delay = Duration::from_millis(5);
        loop {
            let permit = if let Some(diagnostic) = change.renewal() {
                diagnostic.phase("member_admission");
                self.admit_member_write(&diagnostic.token().instance_id, deadline, "renew")
                    .await
                    .map_err(unavailable)?
            } else if let Change::Acquire(_, member, _) = change {
                self.admit_member_write(member, deadline, "acquire")
                    .await
                    .map_err(unavailable)?
            } else {
                None
            };
            change.phase("start_session");
            let mut session = self
                .client
                .start_session()
                .await
                .inspect_err(|error| change.driver_error(error))
                .map_err(unavailable)?;
            match with_member_permit(
                permit.map(|permit| AdmittedTransaction::new(permit, &session)),
                self.change_attempt(change, &mut session),
            )
            .await?
            {
                AttemptOutcome::Finished(result) => return Ok(result),
                AttemptOutcome::Retry(error) => {
                    let backoff = Instant::now();
                    // A competing transaction can retain the shared member row across retries.
                    *last_conflict = Some(error.to_string());
                    tokio::time::sleep(delay).await;
                    delay = (delay * 2).min(Duration::from_millis(100));
                    if let Some(diagnostic) = change.renewal() {
                        diagnostic.backoff_completed(backoff.elapsed());
                    }
                }
            }
        }
    }

    async fn change_attempt(
        &self,
        change: &mut Change<'_>,
        session: &mut ClientSession,
    ) -> Result<AttemptOutcome, OwnershipError> {
        if let Some(diagnostic) = change.renewal() {
            diagnostic.start_attempt();
        }
        change.phase("start_transaction");
        let result = match start_transaction(session).await {
            Ok(()) => match change {
                Change::Acquire(target, instance, placement) => {
                    self.acquire_attempt(target, instance, *placement, session)
                        .await
                }
                Change::Renew(diagnostic) => self.renew_attempt(diagnostic, session).await,
                Change::Release(token) => self.release_attempt(token, session).await,
            },
            Err(error) => Err(AttemptError::Driver(error)),
        };
        let result = match result {
            Ok(result) => result,
            Err(AttemptError::Domain(error)) => {
                let _ = session.abort_guarded().await;
                return Err(error);
            }
            Err(AttemptError::Driver(error)) => {
                change.driver_error(&error);
                let _ = session.abort_guarded().await;
                return if known_aborted(&error) {
                    Ok(AttemptOutcome::Retry(error))
                } else {
                    Err(unavailable(error))
                };
            }
        };
        change.phase("commit");
        match commit_transaction(session).await {
            CommitOutcome::Committed => Ok(AttemptOutcome::Finished(result)),
            CommitOutcome::Retry(error) => {
                change.driver_error(&error);
                Ok(AttemptOutcome::Retry(error))
            }
            // Never expose a token whose majority commit is uncertain.
            CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                change.driver_error(&error);
                Err(unavailable(error))
            }
        }
    }

    async fn acquire_attempt(
        &self,
        target: &AgentPlacementTarget,
        instance: &str,
        placement: &dyn ParentPlacement,
        session: &mut ClientSession,
    ) -> Result<Option<OwnershipLease>, AttemptError> {
        let id = &target.agent_id;
        let parent = target.sandbox_id.as_str();
        let shard_id = i32::from(sandbox_shard_id(parent));
        if self
            .database
            .collection::<Document>(super::super::sandbox_mongo::AGENTS)
            .find_one(doc! {"_id": id.as_str(), "$expr": {"$and": [
                {"$eq": [{"$type": "$sandbox_id"}, "string"]},
                {"$eq": ["$sandbox_id", {"$literal": parent}]},
                {"$eq": [{"$type": "$record.sandbox_id"}, "string"]},
                {"$eq": ["$record.sandbox_id", {"$literal": parent}]},
                {"$in": [{"$type": "$shard_id"}, ["int", "long"]]},
                {"$eq": ["$shard_id", shard_id]},
            ]}})
            .projection(doc! {"_id": 1})
            .session(&mut *session)
            .await?
            .is_none()
        {
            return Err(OwnershipError::Stale.into());
        }
        let row = self
            .owners
            .find_one(doc! {"_id": id.as_str()})
            .session(&mut *session)
            .await?
            .ok_or(OwnershipError::Stale)?;
        super::super::sandbox_mongo::require_version(&row).map_err(invalid)?;
        if row.get_i64("protocol").map_err(invalid)? != i64::from(PROTOCOL_VERSION) {
            return Err(OwnershipError::IncompatibleProtocol.into());
        }
        let epoch = row.get_i64("epoch").map_err(invalid)?;
        let previous = row.get_str("instance_id").ok();
        // A live owner is authoritative even if this process has no local link.
        if self
            .owners
            .find_one(doc! {
                "_id": id.as_str(), "instance_id": {"$type": "string"},
                "$expr": {"$gt": ["$expires_at", "$$NOW"]},
            })
            .session(&mut *session)
            .await?
            .is_some()
        {
            return if previous == Some(instance) {
                Ok(Some(owner_from(&row)?))
            } else {
                Ok(None)
            };
        }
        // Each retry selects from a fresh store sample after checking the incumbent.
        let membership = self.current_membership().await?;
        if placement
            .preferred_member(&target.sandbox_id, &membership)?
            .is_none_or(|member| member.instance_id != instance)
        {
            return Ok(None);
        }
        // The expired row still occupies one slot on its previous member. A
        // same-member reclaim replaces it atomically, even at the load limit.
        let reclaim = previous == Some(instance);
        let prior_member = previous.filter(|_| !reclaim);
        let operation = if reclaim { "reclaim" } else { "acquire" };
        let trace = MemberWrite::start(operation, instance, prior_member, None, Some(session.id()));
        let reserved = trace.observe(self
            .members
            .update_one(
                doc! {
                    "_id": instance, "protocol": i64::from(PROTOCOL_VERSION), "draining": false,
                    "$expr": {"$and": [
                        {"$gt": ["$expires_at", "$$NOW"]},
                        {if reclaim { "$lte" } else { "$lt" }: ["$owned_agents", "$max_owned_agents"]},
                    ]},
                },
                doc! {"$inc": {"owned_agents": if reclaim { 0_i64 } else { 1_i64 }, "renewal_revision": 1_i64}},
            )
            .session(&mut *session))
            .await?;
        if reserved.matched_count != 1 {
            return Ok(None);
        }
        let next_epoch = epoch
            .checked_add(1)
            .filter(|next| *next > 0)
            .ok_or_else(|| invalid("ownership epoch exhausted"))?;
        let acquired = self
            .owners
            .find_one_and_update(
                doc! {
                    "_id": id.as_str(), "epoch": epoch,
                    "$expr": {"$lte": ["$expires_at", "$$NOW"]},
                },
                vec![doc! {"$set": {
                    "instance_id": {"$literal": instance}, "epoch": next_epoch,
                    "expires_at": {"$add": ["$$NOW", DEFAULT_LEASE_MS as i64]},
                }}],
            )
            .return_document(ReturnDocument::After)
            .session(&mut *session)
            .await;
        record_cas(CasWorker::Ownership, acquisition_outcome(&acquired));
        let acquired = acquired?.ok_or(OwnershipError::Stale)?;
        if let Some(previous) = prior_member {
            self.decrement("transfer_release", previous, session)
                .await?;
        }
        Ok(Some(owner_from(&acquired)?))
    }

    async fn renew_attempt(
        &self,
        diagnostic: &mut RenewalDiagnostic<'_>,
        session: &mut ClientSession,
    ) -> Result<Option<OwnershipLease>, AttemptError> {
        let token = diagnostic.token();
        diagnostic.phase("read_member");
        self.open_with_read(&token.instance_id, session).await?;
        diagnostic.phase("fence_member");
        // Writing the member row conflicts with drain and prevents renewing an
        // owner from a stale snapshot of membership.
        let trace = MemberWrite::start(
            "renew",
            &token.instance_id,
            None,
            Some(token),
            Some(session.id()),
        );
        let member = trace
            .observe(
                self.members
                    .update_one(
                        doc! {
                            "_id": &token.instance_id, "draining": false,
                            "protocol": i64::from(PROTOCOL_VERSION),
                            "$expr": {"$gt": ["$expires_at", "$$NOW"]},
                        },
                        doc! {"$inc": {"renewal_revision": 1_i64}},
                    )
                    .session(&mut *session),
            )
            .await?;
        if member.matched_count != 1 {
            return Err(OwnershipError::Stale.into());
        }
        diagnostic.phase("renew_owner");
        let row = self
            .owners
            .find_one_and_update(
                token_filter(token)?,
                vec![doc! {"$set": {
                    "expires_at": {"$add": ["$$NOW", DEFAULT_LEASE_MS as i64]},
                }}],
            )
            .return_document(ReturnDocument::After)
            .session(&mut *session)
            .await?
            .ok_or(OwnershipError::Stale)?;
        Ok(Some(owner_from(&row)?))
    }

    async fn release_attempt(
        &self,
        token: &OwnershipToken,
        session: &mut ClientSession,
    ) -> Result<Option<OwnershipLease>, AttemptError> {
        self.open_with_read(&token.instance_id, session).await?;
        let mut filter = token_filter(token)?;
        // An expired exact token can release its accounting too; a successor's
        // epoch never matches. Repeated/ambiguous releases are idempotent.
        filter.remove("$expr");
        let released = self
            .owners
            .update_one(
                filter,
                doc! {"$set": {
                    "instance_id": mongodb::bson::Bson::Null,
                    "expires_at": mongodb::bson::DateTime::from_millis(0),
                }},
            )
            .session(&mut *session)
            .await?;
        if released.matched_count == 1 {
            self.decrement("release", &token.instance_id, session)
                .await?;
        }
        Ok(None)
    }

    async fn decrement(
        &self,
        operation: &'static str,
        instance: &str,
        session: &mut ClientSession,
    ) -> Result<(), AttemptError> {
        let trace = MemberWrite::start(operation, instance, None, None, Some(session.id()));
        trace
            .observe(
                self.members
                    .update_one(
                        doc! {"_id": instance, "owned_agents": {"$gt": 0_i64}},
                        doc! {"$inc": {"owned_agents": -1_i64}},
                    )
                    .session(session),
            )
            .await?;
        Ok(())
    }
}

fn acquisition_outcome(result: &mongodb::error::Result<Option<Document>>) -> CasOutcome {
    use mongodb::error::{ErrorKind, WriteFailure};
    match result {
        Ok(Some(_)) => CasOutcome::Applied,
        Ok(None) => CasOutcome::StaleFence,
        Err(error) => match error.kind.as_ref() {
            ErrorKind::Command(failure) if failure.code == 112 => CasOutcome::WriteConflict,
            ErrorKind::Write(WriteFailure::WriteError(failure)) if failure.code == 112 => {
                CasOutcome::WriteConflict
            }
            ErrorKind::Io(_) | ErrorKind::Write(WriteFailure::WriteConcernError(_)) => {
                CasOutcome::Unknown
            }
            _ => CasOutcome::Other,
        },
    }
}
