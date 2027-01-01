use super::*;
use crate::{
    agent_manager::shard_router::DispatchRouting,
    sandbox::reconciliation::startup::{
        bound_store_step, scope_is_current, ScopedBindingStore, STORE_STEP,
    },
    store::{
        agent_ownership::{
            active_member,
            admission::{admit_session, store_deadline, AdmittedOpenError},
            MongoAgentOwnership,
        },
        commit_transaction, contention_backoff, is_transient, start_transaction,
        transaction_terminal::{with_member_permit, GuardedSession, GuardedTerminal},
        CommitOutcome, TRANSACTION_ATTEMPTS,
    },
};
use cma_am_mongo_primitives::guarded::{
    check_fence, side_write_with_generation, FenceCheck, GuardedWriteError, TransitionOutcome,
};
use layer2_core::binding_diagnostics::{
    AdapterFailureClass, BindingHold, BindingHoldSample, HoldPhase, HoldReason,
    MAX_HOLDS_PER_REPORTER,
};
use layer2_core::{
    agent_ownership::WorkScope,
    sandbox::{lifecycle::ActiveOpLease, RuntimeBinding, SandboxHome, SandboxStoreError},
    sandbox_shard_id,
};
use layer3_adapter::RuntimeStatus;
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::options::ReadConcern;
use mongodb::{Client, ClientSession, Collection};
use tokio::sync::{watch, Notify};

/// Facts carried across the provider call. The caller fences current membership
/// in the same transaction and dispatches recovery only after confirmed commit.
#[derive(Clone, Copy)]
pub(in crate::sandbox::reconciliation) struct BindingObservation<'a> {
    pub sandbox: &'a Sandbox,
    pub lease: Option<&'a ActiveOpLease>,
    pub generation: u64,
    pub status: &'a RuntimeStatus,
    pub observed_at: SystemTime,
}

#[derive(Debug, PartialEq, Eq)]
pub(in crate::sandbox::reconciliation) enum Publication {
    Published,
    AlreadyObserved,
    Superseded,
    StaleFence,
}

pub(in crate::sandbox::reconciliation) struct MongoBindingPublisher<'a> {
    pub client: &'a Client,
    pub sandboxes: &'a Collection<Document>,
    pub members: Option<&'a Collection<Document>>,
    pub ownership: Option<&'a MongoAgentOwnership>,
    pub routing: &'a DispatchRouting,
    pub shutdown: &'a watch::Receiver<bool>,
    pub sandbox_admitted: &'a Notify,
}

#[async_trait::async_trait]
impl ScopedBindingStore for MongoBindingPublisher<'_> {
    async fn observed_lease(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
        if !scope_is_current(self.routing, scope, self.shutdown) {
            return Err(SandboxStoreError::Conflict);
        }
        let row = self
            .sandboxes
            .find_one(sandbox_identity(sandbox)?)
            .projection(doc! { "op_lease": 1 })
            .read_concern(ReadConcern::majority())
            .await
            .map_err(mongo_error)?
            .ok_or(SandboxStoreError::Conflict)?;
        match row.get("op_lease") {
            None | Some(Bson::Null) => Ok(None),
            Some(lease) => bson::deserialize_from_bson(lease.clone())
                .map(Some)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string())),
        }
    }

    async fn publish_binding(
        &self,
        scope: &WorkScope<'_>,
        observation: BindingObservation<'_>,
    ) -> Result<Publication, SandboxStoreError> {
        enum StepError {
            Retry(mongodb::error::Error),
            Unknown(SandboxStoreError),
            Store(SandboxStoreError),
        }
        let step_err = |error: mongodb::error::Error| {
            if is_transient(&error) {
                StepError::Retry(error)
            } else {
                StepError::Store(mongo_error(error))
            }
        };
        // A repeated observation has no effect to publish. Check the exact
        // binding and active member without queuing behind other Agents' writes.
        if observation.lease.is_none()
            && observation.sandbox.runtime.as_ref().is_some_and(|runtime| {
                runtime.provision_generation == Some(observation.generation)
                    && runtime.boot_id.as_ref() == Some(&observation.status.boot_id)
            })
            && observation.apply_status(&mut observation.sandbox.clone())?
                == Publication::AlreadyObserved
        {
            return bound_store_step(STORE_STEP, "unchanged binding", async {
                if !scope_is_current(self.routing, scope, self.shutdown)
                    || !observation.committed(self.sandboxes).await?
                {
                    return Ok(Publication::Superseded);
                }
                if let Some(members) = self.members {
                    if members
                        .find_one(active_member(scope))
                        .projection(doc! { "_id": 1 })
                        .read_concern(ReadConcern::majority())
                        .await
                        .map_err(mongo_error)?
                        .is_none()
                    {
                        return Ok(Publication::Superseded);
                    }
                }
                Ok(if scope_is_current(self.routing, scope, self.shutdown) {
                    Publication::AlreadyObserved
                } else {
                    Publication::Superseded
                })
            })
            .await;
        }
        let mut last_retry = None;
        for attempt in 0..TRANSACTION_ATTEMPTS {
            contention_backoff(attempt).await;
            if !scope_is_current(self.routing, scope, self.shutdown) {
                return Ok(Publication::Superseded);
            }
            let deadline = store_deadline().min(tokio::time::Instant::now() + STORE_STEP);
            let member = self.members.map(|_| scope.member_instance_id);
            let (mut session, admission) = admit_session::<GuardedSession>(
                self.client,
                self.ownership
                    .and_then(MongoAgentOwnership::member_admission),
                member,
                deadline,
                "reconcile_binding",
            )
            .await
            .map_err(AdmittedOpenError::into_store::<SandboxStoreError>)?;
            let outcome = with_member_permit(admission, async {
                let expired =
                    |msg: &str| StepError::Store(SandboxStoreError::Unavailable(msg.into()));
                tokio::time::timeout(STORE_STEP, start_transaction(&mut session))
                    .await
                    .map_err(|_| expired("binding transaction start deadline exceeded"))?
                    .map_err(&step_err)?;
                let result = tokio::time::timeout(STORE_STEP, async {
                    if let Some(members) = self.members {
                        // Opening with a read avoids leaving a member write locked when
                        // the first command is cancelled by shutdown.
                        members
                            .find_one(doc! { "_id": scope.member_instance_id })
                            .projection(doc! { "_id": 1 })
                            .session(&mut session)
                            .await
                            .map_err(&step_err)?;
                        if members
                            .update_one(
                                active_member(scope),
                                doc! { "$inc": { "effect_revision": 1_i64 } },
                            )
                            .session(&mut session)
                            .await
                            .map_err(&step_err)?
                            .matched_count
                            != 1
                        {
                            return Ok(Publication::Superseded);
                        }
                    }
                    if !scope_is_current(self.routing, scope, self.shutdown) {
                        return Ok(Publication::Superseded);
                    }
                    let result = observation
                        .publish_in(self.sandboxes, &mut session)
                        .await
                        .map_err(StepError::Store)?;
                    Ok(if scope_is_current(self.routing, scope, self.shutdown) {
                        result
                    } else {
                        Publication::Superseded
                    })
                })
                .await
                .unwrap_or_else(|_| Err(expired("binding transaction write deadline exceeded")));
                if !matches!(result, Ok(Publication::Published)) {
                    let _ = tokio::time::timeout(STORE_STEP, session.abort_guarded()).await;
                    return result;
                }
                match tokio::time::timeout(STORE_STEP, commit_transaction(&mut session)).await {
                    Ok(CommitOutcome::Committed) => Ok(Publication::Published),
                    Ok(CommitOutcome::Retry(error)) => Err(StepError::Retry(error)),
                    Ok(CommitOutcome::Failed(error)) => Err(StepError::Store(mongo_error(error))),
                    Ok(CommitOutcome::Unknown(error)) => {
                        Err(StepError::Unknown(mongo_error(error)))
                    }
                    Err(_) => Err(StepError::Unknown(SandboxStoreError::Unavailable(
                        "binding commit deadline exceeded".into(),
                    ))),
                }
            })
            .await;
            match outcome {
                Ok(publication) => return Ok(publication),
                Err(StepError::Retry(error)) => last_retry = Some(error),
                Err(StepError::Unknown(uncertain)) => {
                    return observation
                        .confirm_unknown_commit(self.sandboxes, uncertain)
                        .await;
                }
                Err(StepError::Store(error)) => return Err(error),
            }
        }
        Err(last_retry.map_or(SandboxStoreError::Conflict, mongo_error))
    }

    fn wake_sandbox(&self, _: &SandboxId) {
        self.sandbox_admitted.notify_one();
    }
}

fn sandbox_identity(sandbox: &Sandbox) -> Result<Document, SandboxStoreError> {
    Ok(doc! {
        "_id": sandbox.id.as_str(),
        "owner": sandbox.owner.as_str(),
        "shard_id": i32::from(sandbox_shard_id(sandbox.id.as_str())),
        "revision": signed(sandbox.revision, "sandbox revision")?,
    })
}

impl BindingObservation<'_> {
    #[cfg(test)]
    pub(in crate::sandbox::reconciliation) async fn resolve_commit(
        &self,
        sandboxes: &Collection<Document>,
        budget: std::time::Duration,
        commit: impl std::future::Future<Output = CommitOutcome>,
    ) -> Result<Publication, SandboxStoreError> {
        // An interrupted terminal reply can still have committed the write.
        let uncertain = match tokio::time::timeout(budget, commit).await {
            Ok(CommitOutcome::Committed) => return Ok(Publication::Published),
            Ok(CommitOutcome::Unknown(error)) => mongo_error(error),
            Ok(CommitOutcome::Retry(error) | CommitOutcome::Failed(error)) => {
                return Err(mongo_error(error));
            }
            Err(_) => SandboxStoreError::Unavailable("binding commit deadline exceeded".into()),
        };
        self.confirm_unknown_commit(sandboxes, uncertain).await
    }

    async fn confirm_unknown_commit(
        &self,
        sandboxes: &Collection<Document>,
        uncertain: SandboxStoreError,
    ) -> Result<Publication, SandboxStoreError> {
        if bound_store_step(
            STORE_STEP,
            "binding publication readback",
            self.committed(sandboxes),
        )
        .await?
        {
            Ok(Publication::Published)
        } else {
            Err(uncertain)
        }
    }

    async fn committed(&self, sandboxes: &Collection<Document>) -> Result<bool, SandboxStoreError> {
        let mut next = self.sandbox.clone();
        let runtime = next.runtime.clone().ok_or(SandboxStoreError::Conflict)?;
        next.record_runtime_boot(
            &runtime,
            self.status,
            layer2_core::rfc3339_at(self.observed_at),
        )
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let row = sandboxes
            .find_one(self.row_filter(&next)?)
            .projection(binding_projection())
            .read_concern(ReadConcern::majority())
            .await
            .map_err(mongo_error)?;
        matches_binding(row, &next)
    }

    fn row_filter(&self, sandbox: &Sandbox) -> Result<Document, SandboxStoreError> {
        let lease = match self.lease {
            Some(lease) => doc! {
                "op_lease.op_id": &lease.op_id,
                "op_lease.op_fence": signed(lease.op_fence, "operation fence")?,
                "op_lease.owner_member": &lease.owner_member,
                "op_lease.deadline_at_ms": lease.deadline_at_ms,
                "op_lease.phase": value(&lease.phase)?,
            },
            None => doc! { "op_lease": Bson::Null },
        };
        Ok(doc! {
            "$and": [
                sandbox_identity(sandbox)?,
                doc! { "runtime_generation": signed(self.generation, "runtime generation")? },
                lease,
                doc! { "status": value(&sandbox.status)? },
                doc! { "status": { "$nin": ["failed", "retiring", "retired"] } },
            ],
        })
    }

    pub(in crate::sandbox::reconciliation) async fn publish_in(
        &self,
        sandboxes: &Collection<Document>,
        session: &mut ClientSession,
    ) -> Result<Publication, SandboxStoreError> {
        let sandbox = self.sandbox;
        let id = sandbox.id.as_str();
        if let Some(lease) = self.lease {
            match check_fence(sandboxes, session, id, lease.op_fence)
                .await
                .map_err(guard_error)?
            {
                FenceCheck::Current => {}
                FenceCheck::StaleFence => return Ok(Publication::StaleFence),
                FenceCheck::Superseded => return Ok(Publication::Superseded),
            }
        }
        if sandbox
            .runtime
            .as_ref()
            .is_none_or(|runtime| runtime.provision_generation != Some(self.generation))
        {
            return Ok(Publication::Superseded);
        }
        let row = sandboxes
            .find_one(self.row_filter(sandbox)?)
            .projection(binding_projection())
            .session(&mut *session)
            .await
            .map_err(|error| guard_error(error.into()))?;
        if !matches_binding(row, sandbox)? {
            return Ok(Publication::Superseded);
        }

        let mut next = sandbox.clone();
        let outcome = self.apply_status(&mut next)?;
        if outcome != Publication::Published {
            return Ok(outcome);
        }
        let revision = signed(next.revision, "sandbox revision")?;
        // The transaction writes the same row it read. A concurrent mutation
        // conflicts even if it kept the operation fence or generation.
        side_write_with_generation(
            sandboxes,
            session,
            id,
            self.generation,
            doc! { "$set": {
                "record.runtime.boot_id": &self.status.boot_id,
                "record.updated_at": &next.updated_at,
                "record.revision": revision,
                "updated_at": &next.updated_at,
                "revision": revision,
            } },
        )
        .await
        .map(|outcome| match outcome {
            TransitionOutcome::Applied => Publication::Published,
            TransitionOutcome::Superseded => Publication::Superseded,
            TransitionOutcome::StaleFence => Publication::StaleFence,
        })
        .map_err(guard_error)
    }
}

fn binding_projection() -> Document {
    doc! { "record.runtime": 1, "record.lifecycle.home": 1 }
}

fn matches_binding(row: Option<Document>, expected: &Sandbox) -> Result<bool, SandboxStoreError> {
    #[derive(serde::Deserialize)]
    struct Binding {
        runtime: Option<RuntimeBinding>,
        lifecycle: Option<Lifecycle>,
    }

    #[derive(serde::Deserialize)]
    struct Lifecycle {
        home: Option<SandboxHome>,
    }

    let Some(row) = row else {
        return Ok(false);
    };
    let Some(record) = row.get("record") else {
        return Ok(false);
    };
    // Decode under the same revision and fence so BSON key order and omitted
    // compatibility defaults do not affect the comparison.
    let observed: Binding = bson::deserialize_from_bson(record.clone())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(observed.runtime == expected.runtime
        && observed
            .lifecycle
            .as_ref()
            .and_then(|lifecycle| lifecycle.home.as_ref())
            == expected.lifecycle.home.as_deref())
}

fn value<T: serde::Serialize>(value: &T) -> Result<Bson, SandboxStoreError> {
    bson::serialize_to_bson(value).map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

fn signed(value: u64, field: &str) -> Result<i64, SandboxStoreError> {
    cma_am_mongo_primitives::signed(value, field).map_err(SandboxStoreError::Corrupt)
}

fn guard_error(error: GuardedWriteError) -> SandboxStoreError {
    match error {
        GuardedWriteError::Invalid(detail) => SandboxStoreError::Corrupt(detail),
        GuardedWriteError::Mongo(error) => mongo_error(error),
    }
}

fn mongo_error(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

impl crate::binding_diagnostics::LocalSource for BindingHolds {
    fn sample(&self) -> BindingHoldSample {
        let holds = self.holds.lock().unwrap();
        let wall = SystemTime::now();
        let now = Instant::now();
        let mut sample = BindingHoldSample {
            observed_at: layer2_core::rfc3339_at(wall),
            truncated: holds.len() > MAX_HOLDS_PER_REPORTER,
            holds: Vec::new(),
        };
        for (id, hold) in holds.iter().take(MAX_HOLDS_PER_REPORTER) {
            let Some(diagnostic) = &hold.diagnostic else {
                continue;
            };
            let Some(first_held_at) = diagnostic.first_held_at else {
                continue;
            };
            let Some(owner) = &diagnostic.owner else {
                sample.truncated = true;
                continue;
            };
            if id.as_str().is_empty()
                || id.as_str().len() > 256
                || id.as_str().chars().any(char::is_control)
            {
                sample.truncated = true;
                continue;
            }
            let reason = match hold.reason {
                "unavailable" => HoldReason::Unavailable,
                "raced" => HoldReason::Raced,
                "cancelled" => HoldReason::Cancelled,
                "deadline" => HoldReason::Deadline,
                "corrupt" => HoldReason::Corrupt,
                "conflict" => HoldReason::Conflict,
                "refused" => HoldReason::Refused,
                _ => {
                    sample.truncated = true;
                    continue;
                }
            };
            sample.holds.push(BindingHold {
                sandbox_id: id.clone(),
                owner: owner.clone(),
                reason,
                phase: if diagnostic.retrying {
                    HoldPhase::Retrying
                } else {
                    HoldPhase::Deferred
                },
                first_held_at: layer2_core::rfc3339_at(first_held_at),
                attempts: hold.attempts,
                retry_not_before: if diagnostic.retrying {
                    None
                } else {
                    wall.checked_add(hold.ready_at.saturating_duration_since(now))
                        .map(layer2_core::rfc3339_at)
                },
                adapter_error_class: diagnostic
                    .adapter_unavailable
                    .then_some(AdapterFailureClass::Unavailable),
            });
        }
        sample
    }
}
