//! Follow only immediately due progress; retries and external waits yield the sweep.
use super::execution::{persisted_sandbox_status, SandboxOperationEffects};
use super::fenced_timeout::{
    Confirmed, ExecError, OperationContext, Outcome, RollbackCause, TimeoutPersistence,
};
use super::{SandboxReceiverCustody, SandboxWorker};
use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::native_retire::{RetireTarget, RetirementPublication};
use crate::store::MongoSandboxStore;
use futures_util::future::BoxFuture;
use layer2_core::agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::SandboxId;
use std::sync::Arc;
use std::time::SystemTime;
use tokio::sync::Mutex as AsyncMutex;

mod credential_receiver;
pub(super) use credential_receiver::RegisteredCredentialReceiver;

const SWEEP_PAGES: usize = 4;
type SandboxDuePage = DuePage<SandboxId, (i64, SandboxId)>;

pub(super) struct SealedRetirements {
    store: Arc<MongoSandboxStore>,
    cursor: AsyncMutex<Option<ScopedCursor<SandboxId>>>,
}

#[async_trait::async_trait]
pub(super) trait ScopedSandboxOperations: Send + Sync {
    async fn next_due_page(
        &self,
        routing: &DispatchRouting,
        revision: u64,
        now_ms: i64,
    ) -> Result<Option<SandboxDuePage>, SandboxStoreError>;

    async fn claim_in(
        &self,
        routing: &DispatchRouting,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<SandboxId>,
    ) -> Result<Option<OperationContext>, SandboxStoreError>;

    async fn execute_claimed(
        &self,
        worker: &SandboxWorker,
        claim: &OperationContext,
    ) -> Result<Outcome, SandboxStoreError>;
}

struct RegisteredSandboxOperations<E> {
    store: Arc<MongoSandboxStore>,
    custody: Arc<dyn SandboxReceiverCustody>,
    effects: E,
    cursor: AsyncMutex<Option<ScopedCursor<(i64, SandboxId)>>>,
}

#[async_trait::async_trait]
impl<E: SandboxOperationEffects> ScopedSandboxOperations for RegisteredSandboxOperations<E> {
    async fn next_due_page(
        &self,
        routing: &DispatchRouting,
        revision: u64,
        now_ms: i64,
    ) -> Result<Option<SandboxDuePage>, SandboxStoreError> {
        // Share only discovery state across sweeps. Claims and effects run
        // independently once each sweep has reserved its page.
        let mut cursor = self.cursor.lock().await;
        let Some(view) = routing.snapshot(tokio::time::Instant::now()) else {
            return Ok(None);
        };
        let Some(scope) = view
            .work_scope()
            .filter(|scope| scope.placement_revision == revision)
        else {
            return Ok(None);
        };
        let after = cursor
            .as_ref()
            .filter(|cursor| scope.accepts_cursor(cursor));
        let page = self
            .store
            .due_sandbox_operations(&scope, now_ms, after, super::WORK_BATCH_SIZE)
            .await?;
        if !routing
            .snapshot(tokio::time::Instant::now())
            .is_some_and(|view| {
                view.work_scope()
                    .is_some_and(|scope| scope.placement_revision == revision)
            })
        {
            return Ok(None);
        }
        *cursor = page.next.as_ref().map(|next| ScopedCursor {
            placement_revision: next.placement_revision,
            after: next.after.clone(),
        });
        Ok(Some(page))
    }

    async fn claim_in(
        &self,
        routing: &DispatchRouting,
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
        if incumbent.owner_epoch == 0
            || incumbent.lease.op_kind == MajorOpKind::RetireSandbox
            || !self.effects.supports_operation(incumbent.lease.op_kind)
        {
            return Ok(None);
        }
        let phases = self
            .store
            .sandbox_phases(persisted_sandbox_status(incumbent.lease.op_kind)?.as_str());
        let available = incumbent.lease.lease_until_ms <= phases.server_time_ms().await?;
        let current_member = incumbent.lease.owner_member == scope.member_instance_id;
        if (!available && !current_member) || !placement_accepts(routing, candidate) {
            return Ok(None);
        }
        let mut claim = if available {
            let epoch = if current_member {
                incumbent.owner_epoch
            } else {
                incumbent.owner_epoch.checked_add(1).ok_or(
                    SandboxStoreError::InvalidTransaction("receiver owner epoch is exhausted"),
                )?
            };
            match phases
                .claim_expired_operation(&incumbent, scope.member_instance_id, epoch)
                .await?
            {
                Confirmed::Applied(claim) | Confirmed::Replayed(claim) => claim,
                Confirmed::StaleFence | Confirmed::Superseded => return Ok(None),
            }
        } else {
            incumbent
        };
        // The receiver cannot grant an Executing lease past its deadline.
        if claim.lease.phase == OpExecPhase::Executing
            && claim.lease.deadline_at_ms <= phases.server_time_ms().await?
        {
            if !placement_accepts(routing, candidate)
                || !matches!(
                    phases
                        .mark_fencing_rollback(&claim, Some(RollbackCause::Deadline))
                        .await?,
                    Confirmed::Applied(_) | Confirmed::Replayed(_)
                )
            {
                return Ok(None);
            }
            claim.lease.phase = OpExecPhase::FencingRollback;
            let persisted = self
                .store
                .read_admitted_sandbox_operation(&claim.sandbox_id, candidate.shard_id)
                .await?;
            if persisted.as_ref() != Some(&claim) {
                return Ok(None);
            }
        }
        if !matches!(
            phases.confirm_claim(&claim).await?,
            Confirmed::Applied(()) | Confirmed::Replayed(())
        ) || !placement_accepts(routing, candidate)
        {
            return Ok(None);
        }
        if self.store.confirm_unbound_cold_create(&claim).await? {
            return Ok(placement_accepts(routing, candidate).then_some(claim));
        }
        if !placement_accepts(routing, candidate)
            || self.custody.confirm_epoch(scope, &claim).await? != Some(claim.owner_epoch)
            || !matches!(
                phases.confirm_claim(&claim).await?,
                Confirmed::Applied(()) | Confirmed::Replayed(())
            )
        {
            return Ok(None);
        }
        Ok(placement_accepts(routing, candidate).then_some(claim))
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

fn placement_accepts(routing: &DispatchRouting, candidate: &ScopedCandidate<SandboxId>) -> bool {
    routing
        .snapshot(tokio::time::Instant::now())
        .and_then(|view| view.work_scope().map(|scope| scope.accepts(candidate)))
        .unwrap_or(false)
}

impl SandboxWorker {
    #[cfg(test)]
    pub(super) async fn run_fixture_operation(
        &self,
        id: &SandboxId,
        routing: &DispatchRouting,
    ) -> Result<bool, SandboxStoreError> {
        let work = self
            .scoped_operations
            .get()
            .ok_or(SandboxStoreError::InvalidTransaction(
                "Sandbox fixture operations are unregistered",
            ))?;
        let Some(view) = routing.snapshot(tokio::time::Instant::now()) else {
            return Ok(false);
        };
        let Some(scope) = view.work_scope() else {
            return Ok(false);
        };
        let candidate = ScopedCandidate {
            id: id.clone(),
            sandbox_id: id.clone(),
            shard_id: layer2_core::sandbox_shard_id(id.as_str()),
            placement_revision: scope.placement_revision,
        };
        let Some(_slot) = self.scoped_inflight.reserve(id) else {
            return Ok(false);
        };
        let Some(claim) = work.claim_in(routing, &scope, &candidate).await? else {
            return Ok(false);
        };
        if claim.sandbox_id != *id || claim.lease.owner_member != scope.member_instance_id {
            return Err(SandboxStoreError::Corrupt(
                "Sandbox claim returned another resource or custodian".into(),
            ));
        }
        if !placement_accepts(routing, &candidate) {
            return Ok(false);
        }
        super::diagnostics::executing();
        Ok(!matches!(
            work.execute_claimed(self, &claim).await?,
            Outcome::StaleFence | Outcome::Superseded
        ))
    }

    pub(crate) fn install_sealed_retirements(
        &self,
        store: Arc<MongoSandboxStore>,
    ) -> Result<(), SandboxStoreError> {
        self.sealed_retirements
            .set(SealedRetirements {
                store,
                cursor: AsyncMutex::default(),
            })
            .map_err(|_| {
                SandboxStoreError::InvalidTransaction(
                    "Sandbox retirement settlement is already registered",
                )
            })
    }

    /// Register the admitted operations and receiver custody once, before the
    /// scheduler starts its first scoped sweep.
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
        let custody: Arc<dyn SandboxReceiverCustody> = Arc::new(custody);
        self.scoped_operations
            .set(Arc::new(RegisteredSandboxOperations {
                store: store.clone(),
                custody: custody.clone(),
                effects,
                cursor: AsyncMutex::default(),
            }))
            .map_err(|_| {
                SandboxStoreError::InvalidTransaction(
                    "Sandbox operation handlers are already registered",
                )
            })?;
        self.credential_receiver
            .get_or_init(|| RegisteredCredentialReceiver::new(store, custody));
        Ok(())
    }

    pub(crate) fn run_due_in<'a>(
        &'a self,
        now: SystemTime,
        routing: &'a DispatchRouting,
    ) -> BoxFuture<'a, Result<usize, SandboxStoreError>> {
        Box::pin(self.run_scoped_sweep(now, routing))
    }

    async fn run_scoped_sweep(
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
        let millis = now
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()
            .and_then(|time| i64::try_from(time.as_millis()).ok())
            .ok_or(SandboxStoreError::InvalidTransaction(
                "Sandbox discovery time is out of range",
            ))?;
        let (mut completed, mut first_error) =
            match self.run_sealed_retirements(routing, &scope, millis).await {
                Ok(completed) => (completed, None),
                Err(error) => (0, Some(error)),
            };
        if let Some(receiver) = self.credential_receiver.get() {
            match receiver
                .run_credential_deliveries(self, routing, &scope)
                .await
            {
                Ok(delivered) => completed += delivered,
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        let Some(work) = self.scoped_operations.get() else {
            if self.sealed_retirements.get().is_none() && self.credential_receiver.get().is_none() {
                return Err(SandboxStoreError::InvalidTransaction(
                    "Sandbox operation handlers are unregistered",
                ));
            }
            return first_error.map_or(Ok(completed), Err);
        };
        for _ in 0..SWEEP_PAGES {
            let Some(page) = work
                .next_due_page(routing, scope.placement_revision, millis)
                .await?
            else {
                break;
            };
            let has_next = page.next.is_some();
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
                let claim = match work.claim_in(routing, &current_scope, &candidate).await {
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
                if !placement_accepts(routing, &candidate) {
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
            if !has_next {
                break;
            }
        }
        first_error.map_or(Ok(completed), Err)
    }

    async fn run_sealed_retirements(
        &self,
        routing: &DispatchRouting,
        scope: &WorkScope<'_>,
        now_ms: i64,
    ) -> Result<usize, SandboxStoreError> {
        let Some(retirements) = self.sealed_retirements.get() else {
            return Ok(0);
        };
        let rows = {
            let mut cursor = retirements.cursor.lock().await;
            let after = cursor.as_ref().filter(|after| scope.accepts_cursor(after));
            let rows = retirements
                .store
                .due_sealed_retirements(scope, after, super::WORK_BATCH_SIZE)
                .await?;
            *cursor = rows
                .last()
                .filter(|_| rows.len() == usize::from(super::WORK_BATCH_SIZE))
                .map(|row| ScopedCursor {
                    placement_revision: scope.placement_revision,
                    after: row.sandbox_id.clone(),
                });
            rows
        };
        if rows.is_empty() {
            return Ok(0);
        }
        let retention = self
            .config
            .policy
            .current_sandbox_policy()
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .retention_grace;
        let mut completed = 0;
        let mut first_error = None;
        for row in rows {
            let candidate = ScopedCandidate {
                id: row.sandbox_id.clone(),
                sandbox_id: row.sandbox_id,
                shard_id: row.shard_id,
                placement_revision: scope.placement_revision,
            };
            if !placement_accepts(routing, &candidate) {
                continue;
            }
            let Some(_slot) = self.scoped_inflight.reserve(&candidate.id) else {
                continue;
            };
            // The seal already fenced receiver effects and released the owner
            // slot. Only the exact current seal and settled debt can publish.
            let target = RetireTarget {
                sandbox_id: &candidate.sandbox_id,
                owner: &row.owner,
                op_id: &row.op_lease.op_id,
                write_fence: row.op_lease.op_fence,
            };
            match super::retirement::resume_retirement(
                &retirements.store,
                &target,
                now_ms,
                retention,
            )
            .await
            {
                Ok(RetirementPublication::Retired { .. }) => completed += 1,
                Ok(
                    RetirementPublication::Pending
                    | RetirementPublication::StaleFence
                    | RetirementPublication::Superseded,
                ) => {}
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        first_error.map_or(Ok(completed), Err)
    }
}

#[cfg(test)]
mod paging_tests;
