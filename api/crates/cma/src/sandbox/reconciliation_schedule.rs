//! Binding refresh and retained maintenance share one serialized work budget.
use super::*;
use std::sync::Arc;

impl Sweep {
    pub(super) fn apply_scoped_binding_page(
        &mut self,
        page: StartupPage,
        orphan_fence: Option<u64>,
    ) -> Result<(), SandboxStoreError> {
        match page {
            StartupPage::Settled { next } => {
                self.authority_page_retries = 0;
                let complete = next.is_none();
                self.scoped_binding_cursor = next;
                if complete {
                    self.phase = if orphan_fence.is_some() {
                        Phase::OrphanInventory
                    } else {
                        Phase::PlatformSpend
                    };
                }
                Ok(())
            }
            StartupPage::Retry => {
                self.authority_page_retries = self.authority_page_retries.saturating_add(1);
                if self.authority_page_retries < MAX_AUTHORITY_PAGE_RETRIES {
                    // Preserve this page for the next opportunity. A new
                    // placement discards the enclosing progress.
                    return Err(SandboxStoreError::Conflict);
                }
                tracing::warn!(
                    parent: None,
                    retries = self.authority_page_retries,
                    "scoped binding page retry budget exhausted; advancing to maintenance without orphan cleanup"
                );
                self.authority_page_retries = 0;
                self.scoped_binding_cursor = None;
                self.phase = Phase::PlatformSpend;
                Ok(())
            }
            StartupPage::AuthorityLost => {
                // Preserve this page for the next opportunity. A new placement
                // discards the enclosing progress.
                Err(SandboxStoreError::Conflict)
            }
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
        let page = match source.store.orphan_custody_page(&self.custody_page).await {
            Ok(page) => page,
            Err(SandboxStoreError::Corrupt(_)) => {
                tracing::warn!(parent: None, "global orphan cleanup withheld because durable custody is unreadable");
                self.reset_orphan_inventory(false);
                return Ok(0);
            }
            Err(error) => return Err(error),
        };
        // Keep the last validated page on timeout. The scheduler discards
        // provider and record evidence together when authority changes.
        reconciler.check_orphan_claim().await?;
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
        if self.custody_page.cursor.is_none() {
            custody.storage.include_runtime_aliases(&self.inventory);
            self.phase = Phase::Runtimes;
        }
        Ok(page.visited)
    }
}

tokio::task_local! {
    static PLACEMENT: Arc<ShardView>;
    static ORPHAN_FENCE: u64;
}

impl SandboxReconciler {
    pub(in crate::sandbox::reconciliation) async fn wake_persisted_recovery(
        &self,
        id: &SandboxId,
    ) -> Result<bool, SandboxStoreError> {
        let Ok(view) = PLACEMENT.try_with(Arc::clone) else {
            return Ok(false);
        };
        let scope = view.work_scope().ok_or(SandboxStoreError::Conflict)?;
        self.check_current_sandbox(id)?;
        if !self.store.has_due_sandbox_operation(&scope, id).await? {
            return Ok(false);
        }
        self.check_current_sandbox(id)?;
        self.store.wake_sandbox_executor();
        Ok(true)
    }

    pub(in crate::sandbox::reconciliation) fn check_current_sandbox(
        &self,
        id: &SandboxId,
    ) -> Result<(), SandboxStoreError> {
        let Ok(revision) = PLACEMENT.try_with(|view| view.placement_revision()) else {
            return Ok(());
        };
        let bucket = layer2_core::sandbox_shard_id(id.as_str());
        if self.current_placement().is_some_and(|current| {
            current.placement_revision() == revision
                && current.my_assigned_buckets().binary_search(&bucket).is_ok()
        }) {
            Ok(())
        } else {
            Err(SandboxStoreError::Conflict)
        }
    }

    fn rank_zero(&self, revision: u64) -> Option<Arc<ShardView>> {
        self.current_placement()
            .filter(|view| view.placement_revision() == revision && view.is_rank_zero())
    }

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
        if self
            .store
            .confirm_global_reconciliation(&self.deployment_id, &scope, fence)
            .await?
            && self.rank_zero(revision).is_some()
        {
            Ok(())
        } else {
            Err(SandboxStoreError::Conflict)
        }
    }

    async fn renew_orphan_claim(&self, view: &ShardView) -> Result<Option<u64>, SandboxStoreError> {
        let revision = view.placement_revision();
        let Some(view) = self.rank_zero(revision) else {
            return Ok(None);
        };
        let Some(scope) = view.work_scope() else {
            return Ok(None);
        };
        let result = self
            .store
            .claim_global_reconciliation(&self.deployment_id, &scope)
            .await?;
        Ok(result.filter(|_| self.rank_zero(revision).is_some()))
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
        // Reserved binding work shares the outer opportunity with the prelude.
        let reserved_deadline = self
            .runtime_loss_bounded_proof_enabled
            .then(|| tokio::time::Instant::now() + Duration::from_secs(25));
        let mut progress = self.progress.lock().await;
        let placement = startup_placement.or_else(|| self.current_placement());
        if placement.is_none() && (self.routing.is_some() || !cfg!(test)) {
            *progress = None;
            return Ok(false);
        }
        let placement_revision = placement.as_ref().map(|view| view.placement_revision());
        if progress
            .as_ref()
            .is_some_and(|progress| progress.placement_revision != placement_revision)
        {
            *progress = None;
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
        if *orphan_fence != renewed {
            sweep.reset_orphan_inventory(renewed.is_some() && !self.skip_k8s_orphan_inventory());
            *orphan_fence = renewed;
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
        // A cancelled binding already has protection/backoff from its drop guard.
        sweep.pending_binding = None;
        if let Some(refresh) = binding_refresh.as_mut() {
            refresh.pending_binding = None;
        }
        let _holds_report = self.binding_holds.report_on_drop();
        let mut attempt = telemetry.attempt();
        let started = tokio::time::Instant::now();
        let mut dispatched = false;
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
            let reserved = current.reserved_binding_due(self);
            // Reserve before cursor advancement or I/O. Even a fast preceding
            // step uses this slice; a slow retry starts in the next empty one.
            if reserved && dispatched {
                break false;
            }
            let deadline = if reserved {
                // The bounded path leaves five seconds before the outer timeout.
                let deadline = reserved_deadline.unwrap_or(started + BINDING_OPPORTUNITY);
                if reserved_deadline.is_some() && tokio::time::Instant::now() >= deadline {
                    break false;
                }
                deadline
            } else {
                tokio::time::Instant::now() + OPERATION
            };
            if !refreshing && !current.is_binding_phase() {
                // Set before awaiting, so errors, deadlines and outer cancellation
                // cannot strand future binding work behind this retained item.
                *refresh_required = true;
            }
            attempt.start(current.phase);
            dispatched = true;
            let binding_step = current.phase == Phase::Bindings;
            let routed_binding_page = view.is_some() && current.phase == Phase::Authority;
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
            let result = if routed_binding_page {
                // Scoped adoption bounds admission and drains its admitted
                // bindings. The ordinary per-item timeout would cancel that drain.
                Ok(step.await)
            } else {
                let operation = tokio::time::timeout_at(deadline, step);
                if binding_step {
                    layer3_adapter::binding_diagnostics::scope(deadline, operation).await
                } else {
                    operation.await
                }
            };
            match result {
                Ok(Ok(items)) => attempt.record(items),
                Ok(Err(error)) if current.pending_binding.is_some() => {
                    let reason = match error {
                        SandboxStoreError::Unavailable(_) => "unavailable",
                        SandboxStoreError::Corrupt(_) => "corrupt",
                        SandboxStoreError::Conflict => "conflict",
                        _ => "refused",
                    };
                    self.binding_holds
                        .failed(&current.pending_binding.take().unwrap(), reason);
                    attempt.record(0);
                }
                Err(_) if current.pending_binding.is_some() => {
                    self.binding_holds
                        .failed(&current.pending_binding.take().unwrap(), "deadline");
                    attempt.record(0);
                }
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
            if refreshing && !current.is_binding_phase() {
                // A refresh stops after all bindings. It never performs cleanup.
                // If this consumes the slice, the next invocation gives the
                // retained tail its opportunity instead of refreshing again.
                *binding_refresh = None;
                *refresh_required = false;
            }
            if binding_refresh.is_none() && sweep.phase == Phase::Complete {
                break true;
            }
            if reserved || started.elapsed() >= SLICE {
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
    async fn is_current(
        &self,
        lease: &super::super::homes::OrphanLease,
    ) -> Result<bool, SandboxStoreError> {
        let Ok(revision) = PLACEMENT.try_with(|view| view.placement_revision()) else {
            return Ok(cfg!(test) && lease.fence == 0);
        };
        if lease.placement_revision != revision
            || ORPHAN_FENCE.try_with(|fence| *fence).ok() != Some(lease.fence)
            || !self.rank_zero(revision).is_some_and(|view| {
                view.work_scope()
                    .is_some_and(|scope| scope.member_instance_id == lease.member_instance_id)
            })
        {
            return Ok(false);
        }
        match self.check_orphan_claim().await {
            Ok(()) => Ok(true),
            Err(SandboxStoreError::Conflict) => Ok(false),
            Err(error) => Err(error),
        }
    }
}
