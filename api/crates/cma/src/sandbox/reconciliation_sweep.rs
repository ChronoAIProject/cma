//! Failed bindings advance under a protective hold; other checkpoints require success.
#[cfg(test)]
use super::authority::Authority;
use super::{
    binding_holds::BindingResources,
    corrupt,
    homes::{HomeInventory, HomeInventoryStep, OrphanLease},
    provider_error,
    startup::StartupPage,
    telemetry::{Phase, Telemetry},
    SandboxReconciler, ShardView,
};
use futures_util::future::BoxFuture;
use layer2_core::agent_ownership::ScopedCursor;
#[cfg(test)]
use layer2_core::{
    rfc3339_at,
    sandbox::{Sandbox, SandboxStatus},
};
use layer2_core::{
    sandbox::store::{PageRequest, SandboxStoreError},
    SandboxId,
};
use layer3_adapter::RuntimeObservation;
use std::{
    collections::{HashSet, VecDeque},
    time::{Duration, SystemTime},
};
use tokio::time::Instant;

// Leave five seconds of margin under BackgroundWork's 30-second hard bound.
// Every external call is inside one of these bounded steps, including grouped
// fresh ownership checks + cleanup. Only the read-only fleet listing is retained.
const SLICE: Duration = Duration::from_secs(20);
const OPERATION: Duration = Duration::from_secs(5);
const MAX_AUTHORITY_PAGE_RETRIES: u8 = 3;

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
    inventory_read: Option<RuntimeInventoryRead>,
    #[cfg(test)]
    authority: Authority,
    runtime_index: usize,
    home_inventory: Option<HomeInventory>,
    orphan_custody: Option<OrphanCustody>,
    custody_page: PageRequest,
    scoped_binding_cursor: Option<ScopedCursor<String>>,
    authority_page_retries: u8,
    candidates: VecDeque<SandboxId>,
    candidate_page: PageRequest,
    candidates_finished: bool,
    platform_stop: bool,
}

struct RuntimeInventoryRead {
    started_at: Instant,
    read: BoxFuture<'static, layer3_adapter::Result<Vec<RuntimeObservation>>>,
}

#[derive(Default)]
struct OrphanCustody {
    storage: BindingResources,
    bound_handles: HashSet<String>,
}

#[cfg(test)]
impl OrphanCustody {
    fn from_authority(authority: &Authority, inventory: &[RuntimeObservation]) -> Self {
        Self {
            storage: BindingResources::from_global_authority(authority.items.values(), inventory),
            bound_handles: authority
                .items
                .values()
                .flat_map(|sandbox| {
                    sandbox
                        .runtime
                        .iter()
                        .chain(sandbox.lifecycle.suspended_runtime.as_deref())
                })
                .map(|binding| binding.runtime_id.clone())
                .collect(),
        }
    }
}

impl Default for Sweep {
    fn default() -> Self {
        Self {
            phase: Phase::Inventory,
            inventory: Vec::new(),
            inventory_read: None,
            #[cfg(test)]
            authority: Authority::default(),
            runtime_index: 0,
            home_inventory: None,
            orphan_custody: None,
            custody_page: PageRequest::default(),
            scoped_binding_cursor: None,
            authority_page_retries: 0,
            candidates: VecDeque::new(),
            candidate_page: PageRequest::default(),
            candidates_finished: false,
            platform_stop: false,
        }
    }
}

#[path = "reconciliation_schedule.rs"]
mod schedule;
#[path = "reconciliation_updates.rs"]
pub(super) mod updates;

impl Sweep {
    fn reset_orphan_inventory(&mut self, authorized: bool) {
        if self.phase.is_orphan_scan() {
            self.phase = if authorized {
                Phase::OrphanInventory
            } else {
                Phase::PlatformSpend
            };
            self.inventory.clear();
            self.inventory_read = None;
            self.runtime_index = 0;
            self.home_inventory = None;
            self.orphan_custody = None;
            self.custody_page = PageRequest::default();
        }
    }

    fn is_binding_phase(&self) -> bool {
        matches!(self.phase, Phase::Inventory | Phase::Authority)
    }

    async fn step(
        &mut self,
        reconciler: &SandboxReconciler,
        now: SystemTime,
        view: Option<&ShardView>,
        orphan_fence: Option<u64>,
        shutdown: &tokio::sync::watch::Receiver<bool>,
    ) -> Result<u64, SandboxStoreError> {
        if self.phase.is_orphan_scan() {
            if reconciler.skip_k8s_orphan_inventory() {
                self.reset_orphan_inventory(false);
                return Ok(0);
            }
            if view.is_some() {
                if orphan_fence.is_none() {
                    self.reset_orphan_inventory(false);
                    return Ok(0);
                }
                reconciler.check_orphan_claim().await?;
            }
        }
        match self.phase {
            Phase::Inventory => {
                if view.is_none() && !reconciler.skip_k8s_orphan_inventory() {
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
                    if self.scoped_binding_cursor.is_none() {
                        // A wake only schedules B1's own lease and deadline
                        // discovery. It carries no effect or placement authority.
                        reconciler.store.wake_sandbox_executor();
                    }
                    let page = Box::pin(reconciler.scoped_binding_page(
                        view,
                        self.scoped_binding_cursor.as_ref(),
                        shutdown,
                    ))
                    .await?;
                    self.apply_scoped_binding_page(
                        page,
                        orphan_fence.filter(|_| !reconciler.skip_k8s_orphan_inventory()),
                    )?;
                    return Ok(0);
                }
                #[cfg(test)]
                {
                    let page = reconciler
                        .store
                        .sandbox_runtime_authority(&self.authority.request)
                        .await?;
                    let count = page.items.len() as u64;
                    if page.next.is_none() {
                        // Commit the final discovery page only once all its binding
                        // work has settled. Cancellation must leave the cursor retryable.
                        let mut authority = self.authority.clone();
                        authority.accept(page)?;
                        for row in authority.items.values() {
                            Box::pin(reconciler.exercise_scoped_candidate(row)).await?;
                        }
                        self.authority = authority;
                        self.orphan_custody = Some(OrphanCustody::from_authority(
                            &self.authority,
                            &self.inventory,
                        ));
                        self.phase = if reconciler.skip_k8s_orphan_inventory() {
                            Phase::PlatformSpend
                        } else {
                            Phase::Runtimes
                        };
                    } else {
                        self.authority.accept(page)?;
                    }
                    return Ok(count);
                }
                #[cfg(not(test))]
                return Err(SandboxStoreError::Conflict);
            }
            Phase::OrphanInventory => {
                let pending = self.inventory_read.get_or_insert_with(|| {
                    let adapter = reconciler.adapter.clone();
                    RuntimeInventoryRead {
                        started_at: Instant::now(),
                        read: Box::pin(async move { adapter.runtime_inventory().await }),
                    }
                });
                // The timed turn borrows the read. Cancelling that borrow
                // keeps the provider's in-flight pagination state for retry.
                let result = pending.read.as_mut().await;
                tracing::trace!(parent: None, elapsed = ?pending.started_at.elapsed(), "completed fleet inventory read");
                self.inventory_read = None;
                self.inventory = result.map_err(provider_error)?;
                self.phase = Phase::OrphanAuthority;
                return Ok(self.inventory.len() as u64);
            }
            Phase::OrphanAuthority => {
                return self.read_orphan_custody(reconciler).await;
            }
            Phase::Runtimes => {
                if let Some(observed) = self.inventory.get(self.runtime_index) {
                    let durably_held = if view.is_some() {
                        self.orphan_custody
                            .as_ref()
                            .ok_or_else(|| {
                                corrupt("orphan runtime scan requires complete durable custody")
                            })?
                            .bound_handles
                            .contains(observed.handle.as_str())
                    } else {
                        false
                    };
                    let held = durably_held || reconciler.binding_holds.protects_runtime(observed);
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
                    let custody = self.orphan_custody.take().ok_or_else(|| {
                        corrupt("orphan home scan requires complete durable custody")
                    })?;
                    self.home_inventory = Some(HomeInventory::new(lease, custody.storage));
                }
                let inventory = self.home_inventory.as_mut().expect("inventory initialized");
                match inventory.advance(reconciler, reconciler).await? {
                    HomeInventoryStep::Yielded => {}
                    HomeInventoryStep::Complete => self.phase = Phase::PlatformSpend,
                    HomeInventoryStep::AuthorityLost => {
                        self.reset_orphan_inventory(!reconciler.skip_k8s_orphan_inventory());
                        return Err(SandboxStoreError::Conflict);
                    }
                }
                return Ok(0);
            }
            _ => return self.step_maintenance(reconciler, now, view).await,
        }
        Ok(0)
    }
}

#[cfg(test)]
#[path = "reconciliation_sweep_tests.rs"]
mod tests;

#[cfg(test)]
mod b6_mongo_contracts {
    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn malformed_global_claims_hold_orphans() {
        super::tests::schedule_tests::malformed_global_claims_hold_orphans().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b6_mongo_scope_filters_owned_buckets_before_page_and_resume() {
        super::tests::cadence_tests::mongo_owned_pages().await;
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
    async fn rank_zero_preserves_runtime_alias_custodied_by_another_replica() {
        super::tests::cadence_tests::mongo_foreign_runtime_alias().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn rank_zero_preserves_quarantined_provider_aliases() {
        let (db, store, _) = super::tests::fixtures::mongo::traced_mongo().await;
        let (leader, _) = super::tests::cadence_tests::two_replicas(&db).await;
        store.exercise_quarantined_custody(&db, Some(leader)).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn fleet_inventory_resumes_until_rank_zero_changes() {
        super::tests::schedule_tests::resumes_slow_fleet_inventory().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn explicit_updates_defer_to_existing_worker_ownership() {
        super::tests::policy_tests::explicit_updates::mongo_explicit_update_owner().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn image_update_followup_lost_after_original_revive_is_admitted_once_work_settles() {
        super::tests::policy_tests::explicit_updates::mongo_followup_recovery().await;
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
