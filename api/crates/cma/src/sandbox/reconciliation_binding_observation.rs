use super::*;
use cma_am_mongo_primitives::guarded::{
    check_fence, side_write_with_generation, FenceCheck, GuardedWriteError, TransitionOutcome,
};
use layer2_core::binding_diagnostics::{
    AdapterFailureClass, BindingHold, BindingHoldSample, HoldPhase, HoldReason,
    MAX_HOLDS_PER_REPORTER,
};
use layer2_core::{
    sandbox::{lifecycle::ActiveOpLease, SandboxStatus, SandboxStoreError},
    sandbox_shard_id,
};
use layer3_adapter::RuntimeStatus;
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::{ClientSession, Collection};

/// Facts carried across the provider call. The caller fences current membership
/// in the same transaction and dispatches recovery only after confirmed commit.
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

impl BindingObservation<'_> {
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
        let Some(runtime) = sandbox
            .runtime
            .as_ref()
            .filter(|runtime| runtime.provision_generation == Some(self.generation))
        else {
            return Ok(Publication::Superseded);
        };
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
        let exact = doc! {
            "_id": id,
            "$and": [
                doc! { "owner": sandbox.owner.as_str() },
                doc! { "shard_id": i32::from(sandbox_shard_id(id)) },
                doc! { "revision": signed(sandbox.revision, "sandbox revision")? },
                doc! { "runtime_generation": signed(self.generation, "runtime generation")? },
                lease,
                doc! { "status": value(&sandbox.status)? },
                doc! { "record.runtime": value(&sandbox.runtime)? },
                doc! { "record.lifecycle.home": value(&sandbox.lifecycle.home)? },
                doc! { "status": { "$nin": ["failed", "retiring", "retired"] } },
            ],
        };
        if sandboxes
            .find_one(exact)
            .projection(doc! { "_id": 1 })
            .session(&mut *session)
            .await
            .map_err(|error| guard_error(error.into()))?
            .is_none()
        {
            return Ok(Publication::Superseded);
        }

        if matches!(
            sandbox.status,
            SandboxStatus::Active | SandboxStatus::Pausing
        ) && (!self.status.installation_ready || !self.status.credential_ready)
        {
            return Ok(Publication::Superseded);
        }
        if !sandbox
            .runtime_process_matches(self.status)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?
        {
            return Ok(Publication::Superseded);
        }
        let mut next = sandbox.clone();
        next.record_runtime_boot(
            runtime,
            self.status,
            layer2_core::rfc3339_at(self.observed_at),
        )
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        if next == *sandbox {
            return Ok(Publication::AlreadyObserved);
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

fn value<T: serde::Serialize>(value: &T) -> Result<Bson, SandboxStoreError> {
    bson::serialize_to_bson(value).map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

fn signed(value: u64, field: &str) -> Result<i64, SandboxStoreError> {
    cma_am_mongo_primitives::signed(value, field).map_err(SandboxStoreError::Corrupt)
}

fn guard_error(error: GuardedWriteError) -> SandboxStoreError {
    match error {
        GuardedWriteError::Invalid(detail) => SandboxStoreError::Corrupt(detail),
        GuardedWriteError::Mongo(error) => SandboxStoreError::Unavailable(error.to_string()),
    }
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
