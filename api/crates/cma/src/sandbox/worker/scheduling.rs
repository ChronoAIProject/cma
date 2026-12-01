//! Follow only immediately due progress; retries and external waits yield the sweep.
use super::execution::{persisted_sandbox_status, SandboxOperationEffects};
use super::fenced_timeout::{Confirmed, ExecError, OperationContext, Outcome};
use super::{SandboxReceiverCustody, SandboxWorker};
use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::native_retire::{RetireTarget, RetirementPublication};
use crate::store::MongoSandboxStore;
use layer2_core::agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::SandboxId;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use tokio::sync::Mutex as AsyncMutex;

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

    async fn run_credential_deliveries(
        &self,
        _worker: &SandboxWorker,
        _routing: &DispatchRouting,
        _scope: &WorkScope<'_>,
    ) -> Result<usize, SandboxStoreError> {
        Ok(0)
    }
}

struct RegisteredSandboxOperations<C, E> {
    store: Arc<MongoSandboxStore>,
    custody: C,
    effects: E,
    cursor: AsyncMutex<Option<ScopedCursor<(i64, SandboxId)>>>,
    credential_cursor: AsyncMutex<Option<ScopedCursor<SandboxId>>>,
}

#[async_trait::async_trait]
impl<C: SandboxReceiverCustody, E: SandboxOperationEffects> ScopedSandboxOperations
    for RegisteredSandboxOperations<C, E>
{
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
        if incumbent.lease.op_kind == MajorOpKind::RetireSandbox {
            return Ok(None);
        }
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
        // Receiver confirmation can outlive the placement that selected it.
        if !placement_accepts(routing, candidate) {
            return Ok(None);
        }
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

    async fn run_credential_deliveries(
        &self,
        worker: &SandboxWorker,
        routing: &DispatchRouting,
        scope: &WorkScope<'_>,
    ) -> Result<usize, SandboxStoreError> {
        let rows = {
            let mut cursor = self.credential_cursor.lock().await;
            let after = cursor
                .as_ref()
                .filter(|cursor| scope.accepts_cursor(cursor));
            let rows = self
                .store
                .due_credential_deliveries(
                    scope,
                    after.map(|cursor| &cursor.after),
                    super::WORK_BATCH_SIZE,
                )
                .await?;
            *cursor = rows
                .last()
                .filter(|_| rows.len() == usize::from(super::WORK_BATCH_SIZE))
                .map(|(sandbox, _)| ScopedCursor {
                    placement_revision: scope.placement_revision,
                    after: sandbox.id.clone(),
                });
            rows
        };
        let mut completed = 0;
        let mut first_error = None;
        for (sandbox, epoch) in rows {
            let candidate = ScopedCandidate {
                id: sandbox.id.clone(),
                sandbox_id: sandbox.id.clone(),
                shard_id: layer2_core::sandbox_shard_id(sandbox.id.as_str()),
                placement_revision: scope.placement_revision,
            };
            if !placement_accepts(routing, &candidate) {
                break;
            }
            let Some(_slot) = worker.scoped_inflight.reserve(&candidate.id) else {
                continue;
            };
            let result = async {
                let Some(proof) = self
                    .custody
                    .confirm_active_credential_receiver(scope, &sandbox, epoch)
                    .await?
                else {
                    return Ok(false);
                };
                if !placement_accepts(routing, &candidate) {
                    return Ok(false);
                }
                worker
                    .maintain_active_credential(
                        &self.store,
                        &sandbox,
                        proof,
                        scope.member_instance_id,
                        &|| placement_accepts(routing, &candidate),
                    )
                    .await
            }
            .await;
            match result {
                Ok(true) => completed += 1,
                Ok(false) | Err(SandboxStoreError::Conflict) => {}
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        first_error.map_or(Ok(completed), Err)
    }
}

fn placement_accepts(routing: &DispatchRouting, candidate: &ScopedCandidate<SandboxId>) -> bool {
    routing
        .snapshot(tokio::time::Instant::now())
        .and_then(|view| view.work_scope().map(|scope| scope.accepts(candidate)))
        .unwrap_or(false)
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

impl SandboxWorker {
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
        self.scoped_operations
            .set(Arc::new(RegisteredSandboxOperations {
                store,
                custody,
                effects,
                cursor: AsyncMutex::default(),
                credential_cursor: AsyncMutex::default(),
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
        let Some(work) = self.scoped_operations.get() else {
            if self.sealed_retirements.get().is_none() {
                return Err(SandboxStoreError::InvalidTransaction(
                    "Sandbox operation handlers are unregistered",
                ));
            }
            return first_error.map_or(Ok(completed), Err);
        };
        match work.run_credential_deliveries(self, routing, &scope).await {
            Ok(delivered) => completed += delivered,
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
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
mod paging_tests {
    use super::*;
    use crate::sandbox::worker::fenced_timeout::{OperationResource, QuiescenceTarget};
    use crate::sandbox::worker_tests::harness::Harness;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    #[derive(Default)]
    struct Pages {
        scanned: AtomicUsize,
        refused: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl ScopedSandboxOperations for Pages {
        async fn next_due_page(
            &self,
            _: &DispatchRouting,
            revision: u64,
            _: i64,
        ) -> Result<Option<SandboxDuePage>, SandboxStoreError> {
            let page = self.scanned.fetch_add(1, Ordering::Relaxed);
            let (ids, next) = match page {
                0 => (
                    (0..crate::sandbox::worker::WORK_BATCH_SIZE)
                        .map(|i| format!("sandbox-unavailable-{i:02}"))
                        .collect(),
                    Some(ScopedCursor {
                        placement_revision: revision,
                        after: (1, SandboxId("sandbox-unavailable-49".into())),
                    }),
                ),
                1 => (vec!["sandbox-ready".into()], None),
                _ => panic!("sweep continued after the final page"),
            };
            let candidates = ids
                .into_iter()
                .map(|id| ScopedCandidate {
                    shard_id: layer2_core::sandbox_shard_id(&id),
                    sandbox_id: SandboxId(id.clone()),
                    id: SandboxId(id),
                    placement_revision: revision,
                })
                .collect();
            Ok(Some(DuePage { candidates, next }))
        }

        async fn claim_in(
            &self,
            _: &DispatchRouting,
            scope: &WorkScope<'_>,
            candidate: &ScopedCandidate<SandboxId>,
        ) -> Result<Option<OperationContext>, SandboxStoreError> {
            if candidate.id.as_str() != "sandbox-ready" {
                self.refused.fetch_add(1, Ordering::Relaxed);
                return Ok(None);
            }
            Ok(Some(OperationContext {
                sandbox_id: candidate.id.clone(),
                resource: OperationResource::Sandbox,
                lease: ActiveOpLease::successor(
                    None,
                    "fixture-revive".into(),
                    MajorOpKind::ReviveSandbox,
                    scope.member_instance_id.into(),
                    1,
                )
                .unwrap(),
                owner_epoch: 1,
                runtime_generation: 1,
                attempt: 0,
                quiescence_target: QuiescenceTarget::Allocation {
                    allocation_id: "fixture-allocation".into(),
                    claim: None,
                    controller: None,
                },
            }))
        }

        async fn execute_claimed(
            &self,
            _: &SandboxWorker,
            claim: &OperationContext,
        ) -> Result<Outcome, SandboxStoreError> {
            assert_eq!(claim.sandbox_id.as_str(), "sandbox-ready");
            Ok(Outcome::Published)
        }
    }

    #[tokio::test]
    async fn unavailable_first_page_does_not_hide_claimable_sandbox() {
        let worker = Harness::new(Vec::new(), 0, Duration::ZERO).await.worker;
        let pages = Arc::new(Pages::default());
        assert!(worker.scoped_operations.set(pages.clone()).is_ok());
        assert_eq!(
            worker
                .run_due_in(SystemTime::now(), &DispatchRouting::fixture())
                .await
                .unwrap(),
            1
        );
        assert_eq!(pages.scanned.load(Ordering::Relaxed), 2);
        assert_eq!(
            pages.refused.load(Ordering::Relaxed),
            usize::from(super::super::WORK_BATCH_SIZE)
        );
    }
}
