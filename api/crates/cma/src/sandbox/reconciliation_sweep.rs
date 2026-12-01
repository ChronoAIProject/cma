//! Failed bindings advance under a protective hold; other checkpoints require success.
use super::{
    authority::Authority,
    corrupt,
    homes::{HomeInventory, HomeInventoryStep, OrphanLease},
    provider_error,
    startup::StartupPage,
    telemetry::{Phase, Telemetry},
    SandboxReconciler, ShardView,
};
use layer2_core::agent_ownership::ScopedCursor;
#[cfg(test)]
use layer2_core::rfc3339_at;
use layer2_core::{
    sandbox::{
        store::{PageRequest, SandboxStoreError},
        Sandbox, SandboxStatus,
    },
    SandboxId,
};
use layer3_adapter::RuntimeObservation;
use std::{
    collections::{HashSet, VecDeque},
    time::{Duration, SystemTime},
};

// Leave five seconds of margin under BackgroundWork's 30-second hard bound.
// Every external call is inside one of these bounded steps, including grouped
// fresh ownership checks + cleanup. No pending I/O survives a yielded attempt.
const SLICE: Duration = Duration::from_secs(20);
const OPERATION: Duration = Duration::from_secs(5);
const BINDING_OPPORTUNITY: Duration = Duration::from_secs(20);

#[derive(Default)]
pub(super) struct Progress {
    placement_revision: Option<u64>,
    orphan_fence: Option<u64>,
    sweep: Sweep,
    binding_refresh: Option<Sweep>,
    refresh_required: bool,
    telemetry: Telemetry,
}

struct Sweep {
    phase: Phase,
    inventory: Vec<RuntimeObservation>,
    authority: Authority,
    binding_cursor: Option<SandboxId>,
    pending_binding: Option<SandboxId>,
    runtime_index: usize,
    home_inventory: Option<HomeInventory>,
    scoped_binding_cursor: Option<ScopedCursor<String>>,
    candidates: VecDeque<SandboxId>,
    candidate_page: PageRequest,
    candidates_finished: bool,
    platform_stop: bool,
    explicit_updates_only: bool,
}

impl Default for Sweep {
    fn default() -> Self {
        Self {
            phase: Phase::Inventory,
            inventory: Vec::new(),
            authority: Authority::default(),
            binding_cursor: None,
            pending_binding: None,
            runtime_index: 0,
            home_inventory: None,
            scoped_binding_cursor: None,
            candidates: VecDeque::new(),
            candidate_page: PageRequest::default(),
            candidates_finished: false,
            platform_stop: false,
            explicit_updates_only: false,
        }
    }
}

#[path = "reconciliation_schedule.rs"]
mod schedule;
#[path = "reconciliation_updates.rs"]
mod updates;

impl Sweep {
    fn reset_orphan_inventory(&mut self) {
        if self.phase.is_orphan_scan() {
            self.phase = Phase::OrphanInventory;
            self.inventory.clear();
            self.runtime_index = 0;
            self.home_inventory = None;
        }
    }

    fn next_binding(&self) -> Option<SandboxId> {
        use std::ops::Bound::{Excluded, Unbounded};
        self.authority
            .items
            .range((
                self.binding_cursor.as_ref().map_or(Unbounded, Excluded),
                Unbounded,
            ))
            .next()
            .map(|(id, _)| id.clone())
    }

    fn reserved_binding_due(&self, reconciler: &SandboxReconciler) -> bool {
        self.phase == Phase::Bindings
            && self.next_binding().is_some_and(|id| {
                reconciler
                    .binding_holds
                    .reserved_retry_due(&id, reconciler.runtime_loss_bounded_proof_enabled)
            })
    }

    fn is_binding_phase(&self) -> bool {
        matches!(
            self.phase,
            Phase::Inventory | Phase::Authority | Phase::Bindings
        )
    }

    async fn step(
        &mut self,
        reconciler: &SandboxReconciler,
        now: SystemTime,
        view: Option<&ShardView>,
        orphan_fence: Option<u64>,
        shutdown: &tokio::sync::watch::Receiver<bool>,
    ) -> Result<u64, SandboxStoreError> {
        if view.is_some() && self.phase.is_orphan_scan() {
            if orphan_fence.is_none() {
                self.phase = Phase::PlatformSpend;
                return Ok(0);
            }
            reconciler.check_orphan_claim().await?;
        }
        match self.phase {
            Phase::Inventory => {
                if view.is_none() {
                    self.inventory = reconciler
                        .adapter
                        .runtime_inventory()
                        .await
                        .map_err(provider_error)?;
                }
                self.phase = Phase::Authority;
            }
            Phase::Authority => {
                if let Some(view) = view {
                    let scope = view.work_scope().ok_or(SandboxStoreError::Conflict)?;
                    let publisher = reconciler
                        .binding_publisher
                        .as_ref()
                        .ok_or(SandboxStoreError::Conflict)?;
                    let routing = reconciler
                        .routing
                        .as_ref()
                        .ok_or(SandboxStoreError::Conflict)?;
                    if self.scoped_binding_cursor.is_none() {
                        // A wake only schedules B1's own lease and deadline
                        // discovery. It carries no effect or placement authority.
                        reconciler.store.wake_sandbox_executor();
                    }
                    let started = *reconciler
                        .startup_revision
                        .lock()
                        .expect("reconciliation startup revision");
                    let checkpoint = (started != Some(scope.placement_revision))
                        .then(|| publisher.checkpoint_members())
                        .flatten();
                    let page = if let Some(members) = checkpoint.as_ref() {
                        reconciler
                            .advance_startup_recovery(routing, publisher, members, shutdown)
                            .await?
                    } else {
                        reconciler
                            .recover_binding_page(
                                routing,
                                &scope,
                                self.scoped_binding_cursor.as_ref(),
                                publisher,
                                shutdown,
                            )
                            .await?
                    };
                    match page {
                        StartupPage::Settled { next } => {
                            let complete = next.is_none();
                            self.scoped_binding_cursor = next;
                            if complete {
                                if checkpoint.is_some() {
                                    *reconciler
                                        .startup_revision
                                        .lock()
                                        .expect("reconciliation startup revision") =
                                        Some(scope.placement_revision);
                                }
                                self.phase = Phase::OrphanInventory;
                            }
                        }
                        StartupPage::Retry | StartupPage::AuthorityLost => {
                            // Preserve this page for the next opportunity. A
                            // new placement discards the enclosing progress.
                            return Err(SandboxStoreError::Conflict);
                        }
                    }
                    return Ok(0);
                }
                let page = reconciler
                    .store
                    .sandbox_runtime_authority(&self.authority.request)
                    .await?;
                let items = page.items.len() as u64;
                if self.authority.accept(page)? {
                    reconciler
                        .binding_holds
                        .retain_authority(&self.authority.items);
                    let held = reconciler.binding_holds.held_sandbox_ids();
                    let live_inventory: HashSet<&str> = self
                        .inventory
                        .iter()
                        .map(|observed| observed.sandbox_id.as_str())
                        .collect();
                    self.authority.items.retain(|id, sandbox| {
                        !terminal_retired_without_binding(sandbox)
                            || held.contains(id.as_str())
                            || live_inventory.contains(id.as_str())
                    });
                    self.phase = Phase::Bindings;
                }
                return Ok(items);
            }
            Phase::Bindings => {
                let next = self.next_binding();
                if let Some(id) = next {
                    // Advance before I/O: cancellation must not pin this cursor.
                    // The guard retains protection until a successful fresh check.
                    self.binding_cursor = Some(id.clone());
                    let Some(hold) = reconciler
                        .binding_holds
                        .begin(&self.authority.items[&id], &self.inventory)
                    else {
                        return Ok(0);
                    };
                    self.pending_binding = Some(id.clone());
                    // A retained page is discovery only. Reread before adoption
                    // or recovery so a previous attempt's write is replay-safe.
                    let read = layer3_adapter::binding_diagnostics::measure(
                        layer3_adapter::binding_diagnostics::Stage::DurableRead,
                        reconciler.store.get_sandbox(&id),
                        super::diagnostics::store_outcome,
                    )
                    .await?;
                    let complete = if let Some(sandbox) = read {
                        hold.observe(&sandbox, &self.inventory);
                        sandbox
                            .validate()
                            .map_err(|error| corrupt(&error.to_string()))?;
                        reconciler.check_current_sandbox(&id)?;
                        reconciler
                            .reconcile_binding(&sandbox, &self.inventory, now, false)
                            .await?
                    } else {
                        true
                    };
                    if complete {
                        hold.complete();
                    } else {
                        hold.raced();
                    }
                    self.pending_binding = None;
                    return Ok(1);
                }
                self.authority = Authority::default();
                self.phase = Phase::Runtimes;
            }
            Phase::OrphanInventory => {
                self.inventory = reconciler
                    .adapter
                    .runtime_inventory()
                    .await
                    .map_err(provider_error)?;
                self.phase = Phase::Runtimes;
            }
            Phase::Runtimes => {
                if let Some(observed) = self.inventory.get(self.runtime_index) {
                    let held = reconciler.binding_holds.protects_runtime(observed);
                    if !held {
                        reconciler.reconcile_runtime(observed).await?;
                    }
                    self.runtime_index += 1;
                    return Ok(u64::from(!held));
                }
                self.inventory.clear();
                self.phase = Phase::HomeInventory;
            }
            Phase::HomeInventory => {
                if self.home_inventory.is_none() {
                    let lease = match view.and_then(ShardView::work_scope) {
                        Some(scope) => OrphanLease {
                            member_instance_id: scope.member_instance_id.into(),
                            placement_revision: scope.placement_revision,
                            fence: orphan_fence.ok_or(SandboxStoreError::Conflict)?,
                        },
                        None => OrphanLease {
                            member_instance_id: "fixture-member".into(),
                            placement_revision: 0,
                            fence: 0,
                        },
                    };
                    self.home_inventory = Some(HomeInventory::new(lease));
                }
                let inventory = self.home_inventory.as_mut().expect("inventory initialized");
                match inventory.advance(reconciler, reconciler).await? {
                    HomeInventoryStep::Yielded => {}
                    HomeInventoryStep::Complete => self.phase = Phase::PlatformSpend,
                    HomeInventoryStep::AuthorityLost => return Err(SandboxStoreError::Conflict),
                }
                return Ok(0);
            }
            _ => return self.step_maintenance(reconciler, now, view).await,
        }
        Ok(0)
    }
}

/// `SandboxStatus::Retired` is terminal with no outgoing transitions. Once a
/// validated authority record is retired without a runtime, suspended runtime,
/// operation, loss-recovery obligation, unreleased home, active hold, or live
/// provider runtime advertising its ID, `Phase::Bindings` has nothing to adopt
/// or recover and can skip the per-row reread.
fn terminal_retired_without_binding(sandbox: &Sandbox) -> bool {
    sandbox.status == SandboxStatus::Retired
        && sandbox.runtime.is_none()
        && sandbox.lifecycle.suspended_runtime.is_none()
        && sandbox.lifecycle.operation.is_none()
        && !sandbox.requires_runtime_loss_recovery()
        && sandbox.lifecycle.home.as_ref().is_none_or(|home| {
            home.released
                && home
                    .native_pool
                    .as_deref()
                    .is_none_or(|native| native.cleaned)
        })
}

#[cfg(test)]
#[path = "reconciliation_sweep_tests.rs"]
mod tests;

#[cfg(test)]
mod b6_mongo_contracts {
    use super::tests::fixtures::mongo::*;
    use super::*;
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::store::SandboxReconciliationStore;
    use layer2_core::sandbox_shard_id;
    use mongodb::bson::doc;

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b6_mongo_scope_filters_owned_buckets_before_page_and_resume() {
        let (db, store, queries) = traced_mongo().await;
        let mut ids = Vec::new();
        for index in 0..6 {
            ids.push(insert(&db, &store, index).await);
        }
        let mut buckets: Vec<_> = [1, 3, 5].map(|i| sandbox_shard_id(ids[i].as_str())).into();
        buckets.sort_unstable();
        for index in [0, 2, 4] {
            assert!(buckets
                .binary_search(&sandbox_shard_id(ids[index].as_str()))
                .is_err());
        }
        let initial = WorkScope {
            member_instance_id: "fixture-member",
            protocol: PROTOCOL_VERSION,
            placement_revision: 7,
            buckets: &buckets,
        };
        let first = ScopedCursor {
            placement_revision: 7,
            after: PageRequest::new(2, None).unwrap(),
        };
        queries.lock().unwrap().clear();
        let page = store
            .sandbox_runtime_authority_in(&initial, &first)
            .await
            .unwrap();
        assert_eq!(
            page.items.iter().map(|row| &row.id).collect::<Vec<_>>(),
            [&ids[1], &ids[3]]
        );
        assert_eq!(page.next.as_deref(), Some(ids[3].as_str()));
        let onward = ScopedCursor {
            placement_revision: 7,
            after: PageRequest::new(2, page.next).unwrap(),
        };
        let tail = store
            .sandbox_runtime_authority_in(&initial, &onward)
            .await
            .unwrap();
        assert_eq!(
            tail.items.into_iter().map(|row| row.id).collect::<Vec<_>>(),
            [ids[5].clone()]
        );
        assert!(tail.next.is_none());
        {
            let trace = queries.lock().unwrap();
            assert_eq!(trace.len(), 2);
            for query in trace.iter() {
                let filter = query.get_document("filter").unwrap();
                assert_eq!(filter.keys().next().unwrap(), "shard_id");
                let expected: Vec<_> = buckets.iter().copied().map(i32::from).collect();
                assert_eq!(
                    filter.get_document("shard_id").unwrap(),
                    &doc! {"$in": expected}
                );
                assert_eq!(query.get_document("sort").unwrap(), &doc! {"_id": 1});
            }
            assert_eq!(
                trace[1]
                    .get_document("filter")
                    .unwrap()
                    .get_document("_id")
                    .unwrap(),
                &doc! {"$gt": ids[3].as_str()}
            );
        }
        let new_buckets = [sandbox_shard_id(ids[0].as_str())];
        let next = WorkScope {
            placement_revision: 8,
            buckets: &new_buckets,
            ..initial
        };
        assert_eq!(
            store.sandbox_runtime_authority_in(&next, &onward).await,
            Err(SandboxStoreError::Conflict)
        );
        let restart = ScopedCursor {
            placement_revision: 8,
            ..first
        };
        let fresh = store
            .sandbox_runtime_authority_in(&next, &restart)
            .await
            .unwrap();
        assert_eq!(
            fresh
                .items
                .into_iter()
                .map(|row| row.id)
                .collect::<Vec<_>>(),
            [ids[0].clone()]
        );
        assert!(fresh.next.is_none());
        db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn partial_authority_never_reclaims_and_retries_only_the_unfinished_page() {
        super::tests::policy_tests::partial_authority().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn nonleader_never_reclaims_orphan_after_partial_scan() {
        super::tests::policy_tests::nonleader_authority().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn explicit_updates_defer_to_existing_worker_ownership() {
        super::tests::policy_tests::explicit_updates::mongo_explicit_update_owner().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn two_daily_boundaries_and_release_drift_never_start_update() {
        super::tests::policy_tests::explicit_updates::mongo_release_drift().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn only_admitted_manual_target_resumes_after_spend_lifts() {
        super::tests::policy_tests::explicit_updates::mongo_spend_lift().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn shard_takeover_resumes_fencing_rollback_on_recorded_image() {
        super::tests::policy_tests::explicit_updates::rollback_takeover().await;
    }
}
