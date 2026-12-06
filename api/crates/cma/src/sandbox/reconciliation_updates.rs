//! Retry an explicitly queued image update using its persisted target.
use super::{corrupt, Phase, SandboxReconciler, ShardView, Sweep};
use layer2_core::agent_ownership::ScopedCursor;
use layer2_core::sandbox::store::{
    InactivityPauseCause, ReconciliationSandbox, SandboxImageRotationRequest,
    SandboxInactivityPauseRequest, SandboxStoreError,
};
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use layer2_core::{rfc3339_at, SandboxId};
use std::time::SystemTime;

const MANUAL_UPDATE_CONFLICT_ATTEMPTS: usize = 3;

pub(in crate::sandbox::reconciliation) enum ManualUpdateDecision {
    Schedule { target: String, followup: bool },
    AlreadyActiveOrOpen,
    None,
}

pub(in crate::sandbox::reconciliation) fn classify_manual_update(
    sandbox: &Sandbox,
) -> ManualUpdateDecision {
    // A Paused update finished its original-image Revive but its Op 8
    // admission was deferred or lost with the process. Continue the
    // target that Op 7 retained, whether or not a request is queued.
    if let Some(target) = sandbox
        .pending_followup_update()
        .filter(|_| sandbox.status == SandboxStatus::Active)
    {
        if sandbox.in_flight_operation().is_some() || sandbox.retained_runtime_binding().is_none() {
            return ManualUpdateDecision::AlreadyActiveOrOpen;
        }
        return ManualUpdateDecision::Schedule {
            target: target.into(),
            followup: true,
        };
    }
    let Some(request) = sandbox
        .open_runtime_update_request()
        .filter(|request| !request.automatic)
    else {
        return ManualUpdateDecision::None;
    };
    if request.started_at.is_some()
        || request.failure.is_some()
        || sandbox.in_flight_operation().is_some()
        || !matches!(
            sandbox.status,
            SandboxStatus::Active | SandboxStatus::Paused
        )
        || sandbox.retained_runtime_binding().is_none()
    {
        return ManualUpdateDecision::AlreadyActiveOrOpen;
    }
    ManualUpdateDecision::Schedule {
        target: request.target_version.clone(),
        followup: false,
    }
}

impl SandboxReconciler {
    pub(super) async fn reconcile_runtime_update(
        &self,
        id: &SandboxId,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        for attempt in 1..=MANUAL_UPDATE_CONFLICT_ATTEMPTS {
            self.check_current_sandbox(id)?;
            let sandbox = match self.store.reconciliation_sandbox(id).await? {
                ReconciliationSandbox::Present(sandbox) => sandbox,
                ReconciliationSandbox::Missing => return Ok(false),
                ReconciliationSandbox::Quarantined => return Ok(true),
            };
            sandbox
                .validate()
                .map_err(|error| corrupt(&error.to_string()))?;
            if sandbox.id != *id {
                return Err(corrupt(
                    "runtime update refresh disagrees with its Sandbox identity",
                ));
            }
            self.check_current_sandbox(id)?;
            if sandbox.status == SandboxStatus::Paused {
                if let Some(view) = self.current_placement() {
                    if let Some(scope) = view.work_scope() {
                        let _ = self.store.recover_lost_revive(&sandbox, &scope).await?;
                        self.check_current_sandbox(id)?;
                    }
                }
                self.binding_holds.retire_obsolete(&sandbox);
            }
            if self.binding_holds.contains(id.as_str())
                && !self.binding_holds.allows_manual_update(id)
            {
                return Ok(true);
            }
            let (target, followup) = match classify_manual_update(&sandbox) {
                ManualUpdateDecision::Schedule { target, followup } => (target, followup),
                ManualUpdateDecision::AlreadyActiveOrOpen => return Ok(true),
                ManualUpdateDecision::None => return Ok(false),
            };
            // Admission fences Agent work and rechecks the pinned target.
            match self
                .store
                .schedule_image_rotation(SandboxImageRotationRequest {
                    sandbox_id: id.clone(),
                    requested_at: rfc3339_at(now),
                    expected_runtime_version: target,
                })
                .await
            {
                Ok(outcome) => {
                    if followup {
                        tracing::info!(parent: None,
                            sandbox_id = %id,
                            outcome = ?outcome,
                            "image update follow-up continuation"
                        );
                    }
                    return Ok(true);
                }
                Err(SandboxStoreError::Conflict) => {
                    self.check_current_sandbox(id)?;
                    tracing::debug!(parent: None,
                        sandbox_id = %id,
                        attempt,
                        attempt_limit = MANUAL_UPDATE_CONFLICT_ATTEMPTS,
                        retry = attempt < MANUAL_UPDATE_CONFLICT_ATTEMPTS,
                        followup,
                        "runtime update conflicted with a concurrent writer"
                    );
                }
                Err(error) => return Err(error),
            }
        }
        Ok(true)
    }
}

impl Sweep {
    pub(super) async fn step_maintenance(
        &mut self,
        reconciler: &SandboxReconciler,
        now: SystemTime,
        view: Option<&ShardView>,
    ) -> Result<u64, SandboxStoreError> {
        match self.phase {
            Phase::PlatformSpend => {
                // Once per sweep; a closure entered here alerts from the one
                // writer whose guarded update inserted it.
                self.platform_stop = reconciler.platform_spend_stop(now).await;
                self.phase = Phase::Policy;
                return Ok(1);
            }
            Phase::Policy => {
                // An unavailable pause policy still fails the sweep closed.
                if !self.platform_stop {
                    reconciler.automatic_pause_threshold(now).await?;
                }
                self.phase = Phase::Candidates;
            }
            Phase::Candidates => {
                if self.candidates_finished {
                    self.phase = Phase::Complete;
                } else {
                    let page = if let Some(scope) = view.and_then(ShardView::work_scope) {
                        reconciler
                            .store
                            .sandbox_maintenance_candidates_in(
                                &scope,
                                &ScopedCursor {
                                    placement_revision: scope.placement_revision,
                                    after: self.candidate_page.clone(),
                                },
                            )
                            .await?
                    } else {
                        reconciler
                            .store
                            .sandbox_maintenance_candidates(&self.candidate_page)
                            .await?
                    };
                    let mut previous = self.candidate_page.cursor.as_deref();
                    for id in &page.items {
                        if previous.is_some_and(|previous| previous >= id.as_str()) {
                            return Err(corrupt(
                                "maintenance candidate scan is not strictly ordered",
                            ));
                        }
                        previous = Some(id.as_str());
                    }
                    if page.items.len() > usize::from(self.candidate_page.limit)
                        || page.next.as_ref().is_some_and(|next| {
                            page.items.is_empty() || previous != Some(next.as_str())
                        })
                    {
                        return Err(corrupt("maintenance candidate scan did not advance"));
                    }
                    let visited = page.items.len() as u64;
                    self.candidates_finished = page.next.is_none();
                    self.candidate_page.cursor = page.next;
                    self.candidates = page.items.into();
                    if !self.candidates.is_empty() {
                        self.phase = Phase::Profiles;
                    }
                    return Ok(visited);
                }
            }
            Phase::Profiles => {
                let id = self
                    .candidates
                    .front()
                    .expect("candidate is retained until admission finishes");
                if reconciler.binding_holds.contains(id.as_str()) {
                    if reconciler.binding_holds.allows_manual_update(id)
                        || reconciler.binding_holds.has_own_hold_only(id)
                    {
                        self.phase = Phase::ManualUpdate;
                    } else {
                        self.next_candidate();
                    }
                    return Ok(0);
                }
                reconciler.check_current_sandbox(id)?;
                // Pinned Agents are configuration, not inactivity maintenance.
                // Pause admits only a complete roster, so reconcile it under
                // every pause policy.
                if let Some(agents) = &reconciler.profile_agents {
                    if agents.reconcile_profile_agents(id).await.is_err() {
                        tracing::warn!(parent: None, phase = "profiles", reason = "unavailable", "automatic profile agent reconciliation failed");
                    }
                }
                self.phase = Phase::ManualUpdate;
                return Ok(1);
            }
            Phase::ManualUpdate => {
                if self.skip_held_candidate_for_manual_update(reconciler) {
                    return Ok(0);
                }
                // A platform spend stop defers managed runtime updates: their
                // rotation starts a runtime even on a paused Sandbox, and an
                // outstanding one would keep the candidate from the pause.
                // They run again after the lift (decision 26).
                if reconciler.platform_spend_stop(now).await {
                    self.phase = Phase::IdlePause;
                    return Ok(0);
                }
                let id = self
                    .candidates
                    .front()
                    .expect("candidate is retained until admission finishes");
                if reconciler.reconcile_runtime_update(id, now).await? {
                    self.next_candidate();
                } else {
                    self.phase = Phase::IdlePause;
                }
                return Ok(1);
            }
            Phase::IdlePause => {
                if self.skip_held_candidate(reconciler) {
                    return Ok(0);
                }
                // A sweep can yield or retry after policy changes. Never carry
                // enablement, grace or a threshold across an admission attempt.
                // A platform spend stop is a platform action, not inactivity.
                // Re-read per candidate (cached per interval): a lift mid-sweep
                // must not keep pausing with the platform notice.
                self.platform_stop = reconciler.platform_spend_stop(now).await;
                let (pause_after_seconds, cause) = if self.platform_stop {
                    (0, InactivityPauseCause::PlatformSpendStop)
                } else {
                    let Some(threshold) = reconciler.automatic_pause_threshold(now).await? else {
                        // An unrelated candidate must not hide a later explicit
                        // update when automatic inactivity maintenance is off.
                        self.next_candidate();
                        return Ok(0);
                    };
                    (threshold, InactivityPauseCause::Inactivity)
                };
                let sandbox_id = self
                    .candidates
                    .front()
                    .expect("candidate is retained until admission finishes")
                    .clone();
                reconciler.check_current_sandbox(&sandbox_id)?;
                let outcome = reconciler
                    .store
                    .schedule_inactivity_pause(SandboxInactivityPauseRequest {
                        sandbox_id: sandbox_id.clone(),
                        requested_at: rfc3339_at(now),
                        pause_after_seconds,
                        auto_pause_enabled: true,
                        expected_policy_revision: None,
                        cause,
                    })
                    .await?;
                tracing::info!(parent: None,
                    sandbox_id = %sandbox_id,
                    outcome = ?outcome,
                    threshold_seconds = pause_after_seconds,
                    "automatic sandbox pause decision"
                );
                self.next_candidate();
                return Ok(1);
            }
            Phase::Complete => {}
            _ => unreachable!("only maintenance phases reach the maintenance step"),
        }
        Ok(0)
    }

    // A binding refresh can introduce a hold while this candidate is retained
    // midway through maintenance. Recheck at every admission boundary.
    fn skip_held_candidate(&mut self, reconciler: &SandboxReconciler) -> bool {
        if self
            .candidates
            .front()
            .is_some_and(|id| reconciler.binding_holds.contains(id.as_str()))
        {
            self.next_candidate();
            return true;
        }
        false
    }

    fn skip_held_candidate_for_manual_update(&mut self, reconciler: &SandboxReconciler) -> bool {
        if self.candidates.front().is_some_and(|id| {
            reconciler.binding_holds.contains(id.as_str())
                && !reconciler.binding_holds.allows_manual_update(id)
                && !reconciler.binding_holds.has_own_hold_only(id)
        }) {
            self.next_candidate();
            return true;
        }
        false
    }

    fn next_candidate(&mut self) {
        self.candidates.pop_front();
        self.phase = if self.candidates.is_empty() {
            Phase::Candidates
        } else {
            Phase::Profiles
        };
    }
}

impl SandboxReconciler {
    async fn automatic_pause_threshold(
        &self,
        now: SystemTime,
    ) -> Result<Option<u64>, SandboxStoreError> {
        let policy = self.policy.current_sandbox_policy().await.map_err(|_| {
            SandboxStoreError::Unavailable("sandbox maintenance policy is unavailable".into())
        })?;
        if !self
            .policy
            .automatic_pause_allowed(&rfc3339_at(now))
            .await
            .map_err(|_| {
                SandboxStoreError::Unavailable(
                    "automatic pause enablement policy is unavailable".into(),
                )
            })?
        {
            tracing::debug!(parent: None,
                "automatic sandbox pause is disabled or within its enablement grace period"
            );
            return Ok(None);
        }
        Ok(Some(policy.inactivity_pause_after_seconds))
    }
}
