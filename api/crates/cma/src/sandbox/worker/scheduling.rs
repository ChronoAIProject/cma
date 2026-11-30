//! Follow only immediately due progress; retries and external waits yield the sweep.
use super::execution::{persisted_sandbox_status, SandboxOperationEffects};
use super::fenced_timeout::{Confirmed, ExecError, OperationContext, Outcome};
use super::SandboxWorker;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::store::MongoSandboxStore;
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxLifecycleOperation, SandboxStatus, SandboxWorkStep};
use layer2_core::{rfc3339_at, SandboxId};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

#[async_trait::async_trait]
pub(crate) trait SandboxReceiverCustody: Send + Sync {
    /// Confirm the current member at the recorded receiver. Transfer can
    /// return a successor epoch only after durable confirmation.
    async fn confirm_epoch(
        &self,
        scope: &WorkScope<'_>,
        incumbent: &OperationContext,
    ) -> Result<Option<u64>, SandboxStoreError>;
}

#[async_trait::async_trait]
pub(super) trait ScopedSandboxOperations: Send + Sync {
    fn store(&self) -> &MongoSandboxStore;

    async fn claim_in(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<SandboxId>,
    ) -> Result<Option<OperationContext>, SandboxStoreError>;

    async fn execute_claimed(
        &self,
        worker: &SandboxWorker,
        claim: &OperationContext,
    ) -> Result<Outcome, SandboxStoreError>;
}

struct RegisteredSandboxOperations<C, E> {
    store: Arc<MongoSandboxStore>,
    custody: C,
    effects: E,
}

#[async_trait::async_trait]
impl<C: SandboxReceiverCustody, E: SandboxOperationEffects> ScopedSandboxOperations
    for RegisteredSandboxOperations<C, E>
{
    fn store(&self) -> &MongoSandboxStore {
        &self.store
    }

    async fn claim_in(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<SandboxId>,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        if candidate.id != candidate.sandbox_id || !scope.accepts(candidate) {
            return Ok(None);
        }
        let Some(incumbent) = self
            .store
            .read_admitted_sandbox_operation(&candidate.id, candidate.shard_id)
            .await?
        else {
            return Ok(None);
        };
        let phases = self
            .store
            .sandbox_phases(persisted_sandbox_status(incumbent.lease.op_kind)?.as_str());
        let available = incumbent.lease.lease_until_ms <= phases.server_time_ms().await?;
        let current_member = incumbent.lease.owner_member == scope.member_instance_id;
        if !available && !current_member {
            return Ok(None);
        }
        let Some(epoch) = self.custody.confirm_epoch(scope, &incumbent).await? else {
            return Ok(None);
        };
        if available {
            return Ok(
                match phases
                    .claim_expired_operation(&incumbent, scope.member_instance_id, epoch)
                    .await?
                {
                    Confirmed::Applied(lease) | Confirmed::Replayed(lease) => Some(lease),
                    Confirmed::StaleFence | Confirmed::Superseded => None,
                },
            );
        }
        if epoch != incumbent.owner_epoch {
            return Ok(None);
        }
        Ok(matches!(
            phases.confirm_claim(&incumbent).await?,
            Confirmed::Applied(()) | Confirmed::Replayed(())
        )
        .then_some(incumbent))
    }

    async fn execute_claimed(
        &self,
        worker: &SandboxWorker,
        claim: &OperationContext,
    ) -> Result<Outcome, SandboxStoreError> {
        worker
            .execute_admitted(&self.store, claim, &self.effects)
            .await
            .map_err(|error| match error {
                ExecError::Store(error) => error,
                other => SandboxStoreError::Corrupt(other.to_string()),
            })
    }
}

#[derive(Default)]
pub(super) struct ScopedInFlight(Mutex<HashSet<SandboxId>>);

struct ClaimSlot<'a> {
    worker: &'a ScopedInFlight,
    id: &'a SandboxId,
}

impl ScopedInFlight {
    fn reserve<'a>(&'a self, id: &'a SandboxId) -> Option<ClaimSlot<'a>> {
        let mut current = self.0.lock().expect("Sandbox dispatch reservation");
        current
            .insert(id.clone())
            .then(|| ClaimSlot { worker: self, id })
    }
}

impl Drop for ClaimSlot<'_> {
    fn drop(&mut self) {
        self.worker
            .0
            .lock()
            .expect("Sandbox dispatch reservation")
            .remove(self.id);
    }
}

#[cfg(test)]
#[test]
fn concurrent_sweeps_reserve_each_sandbox_once() {
    let inflight = ScopedInFlight::default();
    let first = SandboxId("fixture-first".into());
    let other = SandboxId("fixture-second".into());
    let slot = inflight.reserve(&first).unwrap();
    assert!(inflight.reserve(&first).is_none());
    let _other_slot = inflight.reserve(&other).unwrap();
    drop(slot);
    assert!(inflight.reserve(&first).is_some());
}

pub(super) fn can_follow(sandbox: &Sandbox) -> bool {
    (sandbox.status == SandboxStatus::CredentialRotating
        && matches!(
            sandbox.work.step,
            SandboxWorkStep::MintRotatedCredential
                | SandboxWorkStep::DeliverRotatedCredential
                | SandboxWorkStep::RevokeRotatedCredential
                | SandboxWorkStep::FinishCredentialRotation
        ))
        || (matches!(
            sandbox.status,
            SandboxStatus::Provisioning | SandboxStatus::Installing
        ) && sandbox.runtime.is_some())
        || (sandbox.work.step == SandboxWorkStep::RunLifecycleOperation
            && sandbox.lifecycle.operation.is_some())
        || (sandbox.status == SandboxStatus::Retiring
            && matches!(
                sandbox.work.step,
                SandboxWorkStep::StopAgents
                    | SandboxWorkStep::RevokeRetirementCredentials
                    | SandboxWorkStep::TeardownRuntime
                    | SandboxWorkStep::MarkRetired
            ))
}

/// Only enum phase names enter telemetry, never operation authority or credentials.
pub(super) fn phase(sandbox: &Sandbox) -> Option<String> {
    sandbox
        .lifecycle
        .operation
        .as_ref()
        .map(|operation| match operation {
            SandboxLifecycleOperation::Pause { phase, .. } => format!("pause.{phase:?}"),
            SandboxLifecycleOperation::Revive { phase, .. } => format!("revive.{phase:?}"),
            SandboxLifecycleOperation::ImageRotation { phase, .. } => format!("rotation.{phase:?}"),
        })
}

impl SandboxWorker {
    pub(crate) fn install_scoped_operations<C, E>(
        &self,
        store: Arc<MongoSandboxStore>,
        custody: C,
        effects: E,
    ) -> Result<(), SandboxStoreError>
    where
        C: SandboxReceiverCustody + 'static,
        E: SandboxOperationEffects + 'static,
    {
        self.scoped_operations
            .set(Arc::new(RegisteredSandboxOperations {
                store,
                custody,
                effects,
            }))
            .map_err(|_| {
                SandboxStoreError::InvalidTransaction(
                    "Sandbox operation handlers are already registered",
                )
            })
    }

    pub(crate) async fn run_due_in(
        &self,
        now: SystemTime,
        routing: &DispatchRouting,
    ) -> Result<usize, SandboxStoreError> {
        let started = tokio::time::Instant::now();
        let Some(initial) = routing.snapshot(started) else {
            return Ok(0);
        };
        let Some(scope) = initial.work_scope() else {
            return Ok(0);
        };
        let work = self
            .scoped_operations
            .get()
            .ok_or(SandboxStoreError::InvalidTransaction(
                "Sandbox operation handlers are unregistered",
            ))?;
        let millis = now
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()
            .and_then(|time| i64::try_from(time.as_millis()).ok())
            .ok_or(SandboxStoreError::InvalidTransaction(
                "Sandbox discovery time is out of range",
            ))?;
        let mut completed = 0;
        let mut first_error = None;
        let page = work
            .store()
            .due_sandbox_operations(&scope, millis, None, super::WORK_BATCH_SIZE)
            .await?;
        for candidate in page.candidates {
            // Parallel sweeps can discover the same still-valid local lease.
            let Some(_slot) = self.scoped_inflight.reserve(&candidate.id) else {
                continue;
            };
            let Some(current) = routing.snapshot(tokio::time::Instant::now()) else {
                return first_error.map_or(Ok(completed), Err);
            };
            let Some(current_scope) = current
                .work_scope()
                .filter(|scope| scope.accepts(&candidate))
            else {
                return first_error.map_or(Ok(completed), Err);
            };
            let claim = match work.claim_in(&current_scope, &candidate).await {
                Ok(Some(claim)) => claim,
                Ok(None) => continue,
                Err(error) => {
                    first_error.get_or_insert(error);
                    continue;
                }
            };
            if claim.sandbox_id != candidate.id
                || claim.lease.owner_member != current_scope.member_instance_id
            {
                first_error.get_or_insert(SandboxStoreError::Corrupt(
                    "Sandbox claim returned another resource or custodian".into(),
                ));
                continue;
            }
            if !routing
                .snapshot(tokio::time::Instant::now())
                .and_then(|view| view.work_scope().map(|scope| scope.accepts(&candidate)))
                .unwrap_or(false)
            {
                return first_error.map_or(Ok(completed), Err);
            }
            match work.execute_claimed(self, &claim).await {
                Ok(Outcome::Superseded | Outcome::StaleFence) => {}
                Ok(_) => completed += 1,
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        first_error.map_or(Ok(completed), Err)
    }

    pub(super) async fn run_scheduled(
        &self,
        id: &SandboxId,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        let started = tokio::time::Instant::now();
        let progressed = self.run_one(id, now).await?;
        if !progressed {
            return Ok(false);
        }
        // Follow committed local progress without waiting for another sweep.
        // Every effect still requires a fresh store-issued lease and fence.
        for _ in 0..16 {
            let Some(sandbox) = self.dependencies.store.get_sandbox(id).await? else {
                break;
            };
            if !can_follow(&sandbox)
                || sandbox.work.attempts != 0
                || !sandbox.work.is_due(&rfc3339_at(now + started.elapsed()))
            {
                break;
            }
            if !self.run_one(id, now + started.elapsed()).await? {
                break;
            }
        }
        Ok(true)
    }
}
