//! Follow only immediately due progress; retries and external waits yield the sweep.
use super::execution::SandboxOperationEffects;
use super::fenced_timeout::{ExecError, OperationContext, Outcome};
use super::{SandboxReceiverCustody, SandboxWorker};
use crate::agent_manager::shard_router::DispatchRouting;
use crate::store::MongoSandboxStore;
use cma_operation_runner::fenced_timeout::{
    retire_sandbox::execute_retire_sandbox,
    retire_sandbox_rules::{
        retirement_cursor, retirement_progress, retirement_sweep_gate, RetirementCursor,
        RetirementSweepAction, RetirementSweepStage,
    },
};
use futures_util::future::BoxFuture;
use layer2_core::agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::SandboxId;
use std::sync::Arc;
use std::time::SystemTime;
use tokio::sync::Mutex as AsyncMutex;

mod credential_receiver;
pub(super) mod receiver_authority;
mod retired_purge;
pub(super) use credential_receiver::RegisteredCredentialReceiver;
use receiver_authority::SandboxDispatchAuthority;

const SWEEP_PAGES: usize = 4;
type SandboxDuePage = DuePage<SandboxId, (i64, SandboxId)>;

pub(super) struct ScopedSandboxClaim {
    context: OperationContext,
    authority: Option<SandboxDispatchAuthority>,
}

pub(super) struct SealedRetirements {
    store: Arc<MongoSandboxStore>,
    cursor: AsyncMutex<Option<ScopedCursor<SandboxId>>>,
    purge_cursor: AsyncMutex<Option<ScopedCursor<SandboxId>>>,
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
        now: SystemTime,
        expected_operation: Option<&str>,
    ) -> Result<Option<ScopedSandboxClaim>, SandboxStoreError>;

    async fn execute_claimed(
        &self,
        worker: &SandboxWorker,
        claim: &ScopedSandboxClaim,
        now: SystemTime,
    ) -> Result<Outcome, SandboxStoreError>;

    async fn release_displaced_claim(
        &self,
        _routing: &DispatchRouting,
        _claim: &ScopedSandboxClaim,
        _candidate: &ScopedCandidate<SandboxId>,
    ) {
    }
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
        _: SystemTime,
        expected_operation: Option<&str>,
    ) -> Result<Option<ScopedSandboxClaim>, SandboxStoreError> {
        self.claim_operation(routing, scope, candidate, expected_operation)
            .await
    }

    async fn execute_claimed(
        &self,
        worker: &SandboxWorker,
        claim: &ScopedSandboxClaim,
        _: SystemTime,
    ) -> Result<Outcome, SandboxStoreError> {
        let Some(authority) = &claim.authority else {
            return Ok(Outcome::Superseded);
        };
        worker
            .execute_admitted_with_authority(
                &self.store,
                &claim.context,
                Some(authority),
                &self.effects,
            )
            .await
            .map_err(|error| match error {
                ExecError::Store(error) => error,
                other => SandboxStoreError::Corrupt(other.to_string()),
            })
    }

    async fn release_displaced_claim(
        &self,
        routing: &DispatchRouting,
        claim: &ScopedSandboxClaim,
        candidate: &ScopedCandidate<SandboxId>,
    ) {
        self.handle_displaced_claim(routing, &claim.context, candidate)
            .await;
    }
}

fn placement_accepts(routing: &DispatchRouting, candidate: &ScopedCandidate<SandboxId>) -> bool {
    routing
        .snapshot(tokio::time::Instant::now())
        .and_then(|view| view.work_scope().map(|scope| scope.accepts(candidate)))
        .unwrap_or(false)
}

impl SandboxWorker {
    pub(in crate::sandbox) async fn run_scoped_operation(
        &self,
        id: &SandboxId,
        routing: &DispatchRouting,
        now: SystemTime,
        expected_operation: Option<&str>,
    ) -> Result<bool, SandboxStoreError> {
        let work = self
            .scoped_operations
            .get()
            .ok_or(SandboxStoreError::InvalidTransaction(
                "Sandbox scoped operations are unregistered",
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
        let Some(claim) = work
            .claim_in(routing, &scope, &candidate, now, expected_operation)
            .await?
        else {
            return Ok(false);
        };
        if claim.context.sandbox_id != *id
            || claim.context.lease.owner_member != scope.member_instance_id
        {
            return Err(SandboxStoreError::Corrupt(
                "Sandbox claim returned another resource or custodian".into(),
            ));
        }
        if !placement_accepts(routing, &candidate) {
            work.release_displaced_claim(routing, &claim, &candidate)
                .await;
            return Ok(false);
        }
        if expected_operation.is_some_and(|expected| {
            claim.context.lease.op_id != expected
                || claim.context.lease.phase
                    != layer2_core::sandbox::lifecycle::OpExecPhase::FencingRollback
        }) {
            return Ok(false);
        }
        #[cfg(test)]
        super::diagnostics::executing();
        let outcome = match work.execute_claimed(self, &claim, now).await {
            Ok(outcome) => outcome,
            Err(error) => {
                work.release_displaced_claim(routing, &claim, &candidate)
                    .await;
                return Err(error);
            }
        };
        if matches!(outcome, Outcome::StaleFence | Outcome::Superseded) {
            work.release_displaced_claim(routing, &claim, &candidate)
                .await;
            return Ok(false);
        }
        Ok(true)
    }

    pub(crate) fn install_sealed_retirements(
        &self,
        store: Arc<MongoSandboxStore>,
    ) -> Result<(), SandboxStoreError> {
        self.sealed_retirements
            .set(SealedRetirements {
                store,
                cursor: AsyncMutex::default(),
                purge_cursor: AsyncMutex::default(),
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
        if self.scoped_operations.get().is_none()
            && self.sealed_retirements.get().is_none()
            && self.credential_receiver.get().is_none()
        {
            return Err(SandboxStoreError::InvalidTransaction(
                "Sandbox operation handlers are unregistered",
            ));
        }
        let mut completed = 0;
        let mut first_error = None;
        if let Some(work) = self.scoped_operations.get() {
            for _ in 0..SWEEP_PAGES {
                let page = match work
                    .next_due_page(routing, scope.placement_revision, millis)
                    .await
                {
                    Ok(Some(page)) => page,
                    Ok(None) => break,
                    Err(error) => {
                        first_error.get_or_insert(error);
                        break;
                    }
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
                    let claim = match work
                        .claim_in(routing, &current_scope, &candidate, now, None)
                        .await
                    {
                        Ok(Some(claim)) => claim,
                        Ok(None) => continue,
                        Err(error) => {
                            first_error.get_or_insert(error);
                            continue;
                        }
                    };
                    if claim.context.sandbox_id != candidate.id
                        || claim.context.lease.owner_member != current_scope.member_instance_id
                    {
                        first_error.get_or_insert(SandboxStoreError::Corrupt(
                            "Sandbox claim returned another resource or custodian".into(),
                        ));
                        continue;
                    }
                    if !placement_accepts(routing, &candidate) {
                        work.release_displaced_claim(routing, &claim, &candidate)
                            .await;
                        return first_error.map_or(Ok(completed), Err);
                    }
                    match work.execute_claimed(self, &claim, now).await {
                        Ok(Outcome::Superseded | Outcome::StaleFence) => {
                            work.release_displaced_claim(routing, &claim, &candidate)
                                .await;
                        }
                        Ok(_) => completed += 1,
                        Err(error) => {
                            work.release_displaced_claim(routing, &claim, &candidate)
                                .await;
                            first_error.get_or_insert(error);
                        }
                    }
                }
                if !has_next {
                    break;
                }
            }
        }
        let mut record = |result: Result<usize, SandboxStoreError>| match result {
            Ok(count) => completed += count,
            Err(error) => {
                first_error.get_or_insert(error);
            }
        };
        record(self.run_sealed_retirements(routing, &scope, millis).await);
        record(self.run_retired_purges(routing, &scope, now).await);
        if let Some(receiver) = self.credential_receiver.get() {
            record(
                receiver
                    .run_credential_deliveries(self, routing, &scope)
                    .await,
            );
        }
        first_error.map_or(Ok(completed), Err)
    }

    // formal: blocked — Page current retirement rows and execute their store calls under placement and the local slot. | MongoDB, policy read and async store calls | retirement_sweep_gate and retirement_cursor select discovery and slot use; execute_retire_sandbox and retirement_progress select the store effects and page result. | sandbox::worker_tests::native_suspension_tests::retirement_tests::b5_mongo_contracts::retirement_remains_discoverable_at_deadline_and_publishes_once
    async fn run_sealed_retirements(
        &self,
        routing: &DispatchRouting,
        scope: &WorkScope<'_>,
        now_ms: i64,
    ) -> Result<usize, SandboxStoreError> {
        let RetirementSweepAction::ReadPage(retirements) = retirement_sweep_gate::<_, ()>(
            RetirementSweepStage::Registration(self.sealed_retirements.get()),
        ) else {
            return Ok(0);
        };
        let rows = {
            let mut cursor = retirements.cursor.lock().await;
            let after = retirement_cursor(
                cursor.as_ref().map(|cursor| RetirementCursor {
                    cursor,
                    placement_revision: cursor.placement_revision,
                }),
                scope.placement_revision,
            );
            let page = retirements
                .store
                .due_sealed_retirements(scope, after, super::WORK_BATCH_SIZE)
                .await?;
            *cursor = page.next;
            page.rows
        };
        if !matches!(
            retirement_sweep_gate::<(), ()>(RetirementSweepStage::PageRows(rows.len())),
            RetirementSweepAction::ReadPolicy
        ) {
            return Ok(0);
        }
        let retention = self
            .config
            .policy
            .current_sandbox_policy()
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .retention_grace;
        let effects = super::retirement::RetirementEffects {
            store: &retirements.store,
            now_ms,
            retention,
        };
        let mut progress = Ok(0);
        for row in rows {
            let candidate = ScopedCandidate {
                id: row.sandbox_id.clone(),
                sandbox_id: row.sandbox_id,
                shard_id: row.shard_id,
                placement_revision: scope.placement_revision,
            };
            let placement = routing
                .snapshot(tokio::time::Instant::now())
                .and_then(|view| view.work_scope().map(|scope| scope.accepts(&candidate)));
            if !matches!(
                retirement_sweep_gate::<(), ()>(RetirementSweepStage::Row {
                    placement,
                    reservation: None,
                }),
                RetirementSweepAction::ReserveSlot
            ) {
                continue;
            }
            let reservation = self.scoped_inflight.reserve(&candidate.id);
            let RetirementSweepAction::ExecuteRow(_slot) =
                retirement_sweep_gate::<(), _>(RetirementSweepStage::Row {
                    placement,
                    reservation: Some(reservation),
                })
            else {
                continue;
            };
            let publication = execute_retire_sandbox(
                &effects,
                &candidate.sandbox_id,
                &row.owner,
                &row.op_lease,
                row.needs_operator_seal,
            )
            .await;
            progress = retirement_progress(progress, publication);
        }
        progress
    }
}

#[cfg(test)]
mod paging_tests;
