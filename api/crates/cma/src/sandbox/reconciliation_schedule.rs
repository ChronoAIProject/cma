//! Binding refresh and retained maintenance share one serialized work budget.
use super::*;
use cma_sandbox_ops::sandbox::reconciliation_loss_observation::{
    confirm_orphan_leader, read_orphan_custody_page, renew_orphan_fence,
};
use cma_sandbox_ops::sandbox::reconciliation_loss_rules::{
    binding_page_action, orphan_custody_page_end, orphan_fence_change, reconciliation_entry,
    reconciliation_orphan_fence,
    reconciliation_orphan_member, reconciliation_placement_matches, reconciliation_queue_refresh,
    reconciliation_rank_zero, reconciliation_refresh_finish, reconciliation_step_deadline,
    reconciliation_unscoped_orphan, BindingPageAction, OrphanFenceChange, ReconciliationEntry,
};
use std::sync::Arc;

impl Sweep {
    // formal: blocked — Apply the original cursor and phase route and keep the existing exhausted-retry warning. | tracing and ScopedCursor | binding_page_action | sandbox::reconciliation::sweep::tests::runtime_update_wake_tests::authority_page_retry_budget_is_bounded_and_never_runs_orphan_cleanup_on_partial_authority
    pub(super) fn apply_scoped_binding_page(
        &mut self,
        page: StartupPage,
        orphan_fence: Option<u64>,
    ) -> Result<(), SandboxStoreError> {
        match binding_page_action(page, self.authority_page_retries, orphan_fence) {
            BindingPageAction::Settled { next, phase } => {
                self.authority_page_retries = 0;
                self.scoped_binding_cursor = next;
                if let Some(phase) = phase {
                    self.phase = phase;
                }
                Ok(())
            }
            BindingPageAction::Retry { attempts } => {
                self.authority_page_retries = attempts;
                Err(SandboxStoreError::Conflict)
            }
            BindingPageAction::Exhausted { attempts, phase } => {
                tracing::warn!(
                    parent: None,
                    retries = attempts,
                    "scoped binding page retry budget exhausted; advancing to maintenance without orphan cleanup"
                );
                self.authority_page_retries = 0;
                self.scoped_binding_cursor = None;
                self.phase = phase;
                Ok(())
            }
            BindingPageAction::AuthorityLost => Err(SandboxStoreError::Conflict),
        }
    }

    pub(super) async fn read_orphan_custody(
        &mut self,
        reconciler: &SandboxReconciler,
    ) -> Result<u64, SandboxStoreError> {
        let source = reconciler
            .binding_publisher
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        // Keep the last validated page on timeout. The scheduler discards
        // provider and record evidence together when authority changes.
        let Some(page) = read_orphan_custody_page(
            source.store.orphan_custody_page(&self.custody_page),
            reconciler.check_orphan_claim(),
        )
        .await?
        else {
            tracing::warn!(parent: None, "global orphan cleanup withheld because durable custody is unreadable");
            self.reset_orphan_inventory(false);
            return Ok(0);
        };
        let custody = self
            .orphan_custody
            .get_or_insert_with(OrphanCustody::default);
        for sandbox in &page.sandboxes {
            custody.storage.include_sandbox(sandbox);
            custody.bound_handles.extend(
                sandbox
                    .runtime
                    .iter()
                    .chain(sandbox.lifecycle.suspended_runtime.as_deref())
                    .map(|binding| binding.runtime_id.clone()),
            );
        }
        let held = page.quarantined;
        custody.bound_handles.extend(held.handles.iter().cloned());
        custody.storage.include_quarantined(
            held.ids,
            held.handles,
            held.volumes,
            held.storage_generations,
            held.claims,
        );
        self.custody_page.cursor = page.next;
        if let Some(phase) = orphan_custody_page_end(&self.custody_page.cursor) {
            custody.storage.include_runtime_aliases(&self.inventory);
            self.phase = phase;
        }
        Ok(page.visited)
    }
}

tokio::task_local! {
    static PLACEMENT: Arc<ShardView>;
    static ORPHAN_FENCE: u64;
}

impl SandboxReconciler {
    // formal: blocked — Read the task-local and live routing snapshots before qualifying the stored bucket. | Tokio task-local and ShardView | reconciliation_placement_matches | sandbox::reconciliation::sweep::b6_mongo_contracts::b6_mongo_scope_filters_owned_buckets_before_page_and_resume
    pub(in crate::sandbox::reconciliation) fn check_current_sandbox(
        &self,
        id: &SandboxId,
    ) -> Result<(), SandboxStoreError> {
        let Ok(revision) = PLACEMENT.try_with(|view| view.placement_revision()) else {
            return Ok(());
        };
        let bucket = layer2_core::sandbox_shard_id(id.as_str());
        let current = self.current_placement();
        let observation = current
            .as_ref()
            .map(|view| (view.placement_revision(), view.my_assigned_buckets()));
        if reconciliation_placement_matches(revision, observation, bucket) {
            Ok(())
        } else {
            Err(SandboxStoreError::Conflict)
        }
    }

    // formal: blocked — Read the current ShardView from the router and select the exact admitted leader. | ShardView | reconciliation_rank_zero | sandbox::reconciliation::sweep::b6_mongo_contracts::nonleader_never_reclaims_orphan_after_partial_scan
    fn rank_zero(&self, revision: u64) -> Option<Arc<ShardView>> {
        reconciliation_rank_zero(
            revision,
            self.current_placement().map(|view| {
                let observed = view.placement_revision();
                let is_leader = view.is_rank_zero();
                (view, observed, is_leader)
            }),
        )
    }

    // formal: blocked — Read the scoped fence and original leader, then confirm the Store claim before rereading leadership. | Tokio task-local and SandboxReconciliationStore | confirm_orphan_leader | sandbox::reconciliation::sweep::b6_mongo_contracts::nonleader_never_reclaims_orphan_after_partial_scan
    pub(in crate::sandbox::reconciliation) async fn check_orphan_claim(
        &self,
    ) -> Result<(), SandboxStoreError> {
        let Ok(revision) = PLACEMENT.try_with(|view| view.placement_revision()) else {
            return Ok(());
        };
        let fence = ORPHAN_FENCE
            .try_with(|fence| *fence)
            .map_err(|_| SandboxStoreError::Conflict)?;
        let view = self
            .rank_zero(revision)
            .ok_or(SandboxStoreError::Conflict)?;
        let scope = view.work_scope().ok_or(SandboxStoreError::Conflict)?;
        confirm_orphan_leader(
            self.store
                .confirm_global_reconciliation(&self.deployment_id, &scope, fence),
            || self.rank_zero(revision),
            || SandboxStoreError::Conflict,
        )
        .await
    }

    async fn renew_orphan_claim(&self, view: &ShardView) -> Result<Option<u64>, SandboxStoreError> {
        let revision = view.placement_revision();
        let Some(view) = self.rank_zero(revision) else {
            return Ok(None);
        };
        let Some(scope) = view.work_scope() else {
            return Ok(None);
        };
        renew_orphan_fence(
            self.store
                .claim_global_reconciliation(&self.deployment_id, &scope),
            || self.rank_zero(revision),
        )
        .await
    }

    #[cfg(test)]
    pub(crate) async fn run_due(&self, now: SystemTime) -> Result<bool, SandboxStoreError> {
        let (_signal, shutdown) = tokio::sync::watch::channel(false);
        self.supervised_for_test(now, &shutdown).await
    }

    /// Build the supervised sweep in this synchronous frame and pin it on the
    /// heap, so the test bridge keeps only a pointer while it runs.
    #[cfg(test)]
    fn supervised_for_test<'a>(
        &'a self,
        now: SystemTime,
        shutdown: &'a tokio::sync::watch::Receiver<bool>,
    ) -> futures_util::future::BoxFuture<'a, Result<bool, SandboxStoreError>> {
        Box::pin(self.run_due_supervised(now, shutdown, None))
    }

    pub(in crate::sandbox::reconciliation) async fn run_due_supervised(
        &self,
        now: SystemTime,
        shutdown: &tokio::sync::watch::Receiver<bool>,
        startup_placement: Option<Arc<ShardView>>,
    ) -> Result<bool, SandboxStoreError> {
        if *shutdown.borrow() {
            return Ok(true);
        }
        let mut progress = self.progress.lock().await;
        let placement = startup_placement.or_else(|| self.current_placement());
        let placement_revision = placement.as_ref().map(|view| view.placement_revision());
        match reconciliation_entry(
            cfg!(test),
            self.routing.is_some(),
            placement_revision,
            progress.as_ref().map(|progress| progress.placement_revision),
        ) {
            ReconciliationEntry::Refused => {
                *progress = None;
                return Ok(false);
            }
            ReconciliationEntry::Reset => *progress = None,
            ReconciliationEntry::Reuse => {}
        }
        // Independent of sweep progress: a failing earlier phase must not hold
        // back platform spend transitions (contract §5.3).
        self.platform_spend_stop(now).await;
        if placement.is_none() {
            self.reconcile_pending_homes(now).await;
        }
        // The progress lock serializes both lanes, including outer cancellation.
        #[cfg(test)]
        if placement.is_none() && self.failed_runtime_recovery.is_some() {
            let mut recovery = self.recovery_schedule.lock().await;
            // A platform spend stop defers automatic recovery, as it defers
            // managed runtime updates (decision 26): recovery reopens a failed
            // Sandbox as Active through an image rotation that starts a
            // runtime. Candidates keep their eligibility and recover after
            // the lift; the deferred turn goes to the ordinary sweep.
            if recovery.take_turn() && !self.platform_spend_stop(now).await {
                recovery.run(self).await?;
                return Ok(false);
            }
        }
        let Progress {
            placement_revision: _,
            sweep,
            binding_refresh,
            refresh_required,
            telemetry,
            orphan_fence,
        } = progress.get_or_insert_with(|| Progress {
            placement_revision,
            ..Progress::default()
        });
        let renewed = match placement.as_ref() {
            Some(view) => match self.renew_orphan_claim(view).await {
                Ok(fence) => fence,
                Err(error) => {
                    tracing::warn!(parent: None,
                        placement_revision = view.placement_revision(),
                        %error, "global reconciliation claim unavailable"
                    );
                    None
                }
            },
            None => None,
        };
        match orphan_fence_change(*orphan_fence, renewed) {
            OrphanFenceChange::Unchanged => {}
            OrphanFenceChange::Lost => {
                sweep.reset_orphan_inventory(false);
                *orphan_fence = None;
            }
            OrphanFenceChange::Acquired(fence) => {
                sweep.reset_orphan_inventory(!self.skip_k8s_orphan_inventory());
                *orphan_fence = Some(fence);
            }
        }
        if let (Some(view), Some(fence)) = (&placement, renewed) {
            PLACEMENT
                .scope(
                    view.clone(),
                    ORPHAN_FENCE.scope(fence, async {
                        self.check_orphan_claim().await?;
                        self.reconcile_pending_homes(now).await;
                        Ok::<(), SandboxStoreError>(())
                    }),
                )
                .await?;
        }
        // A retained tail gets a fresh binding pass before its next opportunity.
        // Its own cursor and uncertain cleanup item are never reset or skipped.
        if *refresh_required && binding_refresh.is_none() {
            *binding_refresh = Some(Sweep::default());
        }
        let _holds_report = self.binding_holds.report_on_drop();
        let mut attempt = telemetry.attempt();
        let started = tokio::time::Instant::now();
        let complete = loop {
            if *shutdown.borrow() {
                break false;
            }
            let refreshing = binding_refresh.is_some();
            let current = binding_refresh.as_mut().unwrap_or(&mut *sweep);
            let view = self.current_placement();
            if view.as_ref().map(|view| view.placement_revision()) != placement_revision {
                break false;
            }
            if reconciliation_queue_refresh(refreshing, current.phase) {
                // Set before awaiting, so errors, deadlines and outer cancellation
                // cannot strand future binding work behind this retained item.
                *refresh_required = true;
            }
            attempt.start(current.phase);
            let bounded = reconciliation_step_deadline(view.is_some(), current.phase);
            let fence = *orphan_fence;
            let step = async {
                let run = Box::pin(current.step(self, now, view.as_deref(), fence, shutdown));
                match (view.as_ref(), fence) {
                    (Some(view), Some(fence)) => {
                        PLACEMENT
                            .scope(view.clone(), ORPHAN_FENCE.scope(fence, run))
                            .await
                    }
                    (Some(view), None) => PLACEMENT.scope(view.clone(), run).await,
                    (None, _) => run.await,
                }
            };
            let result = if bounded {
                tokio::time::timeout(OPERATION, step).await
            } else {
                // Scoped adoption bounds admission and drains its admitted
                // bindings. The ordinary per-item timeout would cancel that drain.
                Ok(step.await)
            };
            match result {
                Ok(Ok(items)) => attempt.record(items),
                Ok(Err(error)) => {
                    if error == SandboxStoreError::Conflict && current.phase.is_orphan_scan() {
                        current.reset_orphan_inventory(!self.skip_k8s_orphan_inventory());
                    }
                    attempt.finish("unavailable");
                    return Err(error);
                }
                Err(_) => {
                    attempt.finish("deadline");
                    return Err(SandboxStoreError::Unavailable(
                        "sandbox maintenance operation deadline exceeded".into(),
                    ));
                }
            }
            let refresh = refreshing.then_some(current.phase);
            let finish = reconciliation_refresh_finish(refresh, sweep.phase);
            if finish.clear_refresh {
                // A refresh stops after all bindings. It never performs cleanup.
                // If this consumes the slice, the next invocation gives the
                // retained tail its opportunity instead of refreshing again.
                *binding_refresh = None;
                *refresh_required = false;
            }
            if finish.complete {
                break true;
            }
            if started.elapsed() >= SLICE {
                break false;
            }
            tokio::task::yield_now().await;
        };
        attempt.finish(if complete { "complete" } else { "yielded" });
        drop(attempt);
        if complete {
            *progress = None;
        }
        Ok(complete)
    }
}

#[async_trait::async_trait]
impl super::super::homes::OrphanLeaseCheck for SandboxReconciler {
    // formal: blocked — Compare the lease with the current captured scope before the existing Store confirmation. | Tokio task-local and ShardView | reconciliation_unscoped_orphan, reconciliation_orphan_fence and reconciliation_orphan_member | sandbox::reconciliation::sweep::b6_mongo_contracts::nonleader_never_reclaims_orphan_after_partial_scan
    async fn is_current(
        &self,
        lease: &super::super::homes::OrphanLease,
    ) -> Result<bool, SandboxStoreError> {
        let Ok(revision) = PLACEMENT.try_with(|view| view.placement_revision()) else {
            return Ok(reconciliation_unscoped_orphan(cfg!(test), lease.fence));
        };
        if !reconciliation_orphan_fence(
            lease.placement_revision,
            lease.fence,
            revision,
            ORPHAN_FENCE.try_with(|fence| *fence).ok(),
        ) {
            return Ok(false);
        }
        let view = self.rank_zero(revision);
        let member = view
            .as_ref()
            .and_then(|view| view.work_scope())
            .map(|scope| scope.member_instance_id);
        if !reconciliation_orphan_member(&lease.member_instance_id, member) {
            return Ok(false);
        }
        match self.check_orphan_claim().await {
            Ok(()) => Ok(true),
            Err(SandboxStoreError::Conflict) => Ok(false),
            Err(error) => Err(error),
        }
    }
}
