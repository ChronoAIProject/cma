//! Retry an explicitly queued image update using its persisted target.
use super::reconciliation_binding_holds::BindingHolds;
use super::reconciliation_direct_attempt_rules::{direct_update_paused, qualified_direct_sandbox};
use super::reconciliation_maintenance_rules::*;
use super::rules::Phase;
use super::sandbox::reconciliation_platform::{PlatformSpendSchedule, PlatformSpendSweep};
use layer2_core::agent_ownership::{ScopedCursor, WorkScope};
use layer2_core::sandbox::store::{
    InactivityPauseCause, PageRequest, ReconciliationSandbox, SandboxImageRotationRequest,
    SandboxInactivityPauseRequest, SandboxMaintenanceStore, SandboxReconciliationStore,
    SandboxStoreError,
};
use layer2_core::sandbox::{AgentService, SandboxPolicySource};
use layer2_core::{rfc3339_at, SandboxId};
use std::{collections::VecDeque, time::SystemTime};

use super::reconciliation_updates::{classify_manual_update, ManualUpdateDecision};

#[derive(Default)]
pub struct MaintenanceProgress {
    candidates: VecDeque<SandboxId>,
    candidate_page: PageRequest,
    candidates_finished: bool,
    platform_stop: bool,
}

pub struct MaintenancePorts<'a, S: ?Sized, Placement> {
    pub store: &'a S,
    pub policy: &'a dyn SandboxPolicySource,
    pub binding_holds: &'a BindingHolds,
    pub profile_agents: Option<&'a AgentService>,
    pub platform_schedule: &'a PlatformSpendSchedule,
    pub platform_spend: Option<&'a dyn PlatformSpendSweep>,
    pub check_current: &'a (dyn Fn(&SandboxId) -> Result<(), SandboxStoreError> + Sync),
    pub current_placement: &'a (dyn Fn() -> Option<Placement> + Sync),
    pub work_scope: for<'scope> fn(&'scope Placement) -> Option<WorkScope<'scope>>,
}

impl<S, Placement> MaintenancePorts<'_, S, Placement>
where
    S: SandboxReconciliationStore + SandboxMaintenanceStore + ?Sized,
    Placement: Send + Sync,
{
    // formal: blocked — Recheck placement and original Store custody around each exact image admission, and preserve the three-conflict bound. | SandboxReconciliationStore and SandboxMaintenanceStore | maintenance_read_disposition, qualified_direct_sandbox, direct_update_paused, maintenance_hold_allows and maintenance_conflict_retry | maintenance_runtime_update_consumes_quarantine_and_only_retries_three_conflicts
    pub async fn reconcile_runtime_update(
        &self,
        id: &SandboxId,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        for attempt in 1..=MANUAL_UPDATE_CONFLICT_ATTEMPTS {
            (self.check_current)(id)?;
            let observed = match self.store.reconciliation_sandbox(id).await? {
                ReconciliationSandbox::Present(sandbox) => MaintenanceRead::Present(sandbox),
                ReconciliationSandbox::Missing => MaintenanceRead::Missing,
                ReconciliationSandbox::Quarantined => MaintenanceRead::Quarantined,
            };
            let sandbox = match maintenance_read_disposition(observed) {
                Ok(sandbox) => sandbox,
                Err(consumed) => return Ok(consumed),
            };
            sandbox
                .validate()
                .map_err(|error| corrupt(&error.to_string()))?;
            if !qualified_direct_sandbox(true, sandbox.id.as_str(), id.as_str()) {
                return Err(corrupt(
                    "runtime update refresh disagrees with its Sandbox identity",
                ));
            }
            (self.check_current)(id)?;
            if direct_update_paused(sandbox.status) {
                if let Some(view) = (self.current_placement)() {
                    if let Some(scope) = (self.work_scope)(&view) {
                        let _ = self.store.recover_lost_revive(&sandbox, &scope).await?;
                        (self.check_current)(id)?;
                    }
                }
                self.binding_holds.retire_obsolete(&sandbox);
            }
            let held = self.binding_holds.contains(id.as_str());
            let manual = held && self.binding_holds.allows_manual_update(id);
            if !maintenance_hold_allows(held, manual, false) {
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
                    (self.check_current)(id)?;
                    let retry = maintenance_conflict_retry(attempt);
                    tracing::debug!(parent: None,
                        sandbox_id = %id,
                        attempt,
                        attempt_limit = MANUAL_UPDATE_CONFLICT_ATTEMPTS,
                        retry,
                        followup,
                        "runtime update conflicted with a concurrent writer"
                    );
                    if !retry {
                        return Ok(true);
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Ok(true)
    }
}

impl MaintenanceProgress {
    // formal: no decision — Construct the existing cursor state with its retained queue and completion flag.
    pub fn from_candidates(candidates: VecDeque<SandboxId>, candidates_finished: bool) -> Self {
        Self {
            candidates,
            candidates_finished,
            ..Self::default()
        }
    }

    // formal: blocked — Await the policy, cursor page, profile and admission effects appropriate to the current sweep phase. | SandboxPolicySource, SandboxMaintenanceStore and PlatformSpendSchedule | maintenance_page, maintenance_candidate_phase, maintenance_profile_route, maintenance_update_phase, maintenance_try_inactivity and maintenance_pause | resumed_idle_phase_reads_new_threshold_and_retries_unavailable_policy
    pub async fn step<S, Placement>(
        &mut self,
        phase: &mut Phase,
        ports: &MaintenancePorts<'_, S, Placement>,
        now: SystemTime,
        scope: Option<WorkScope<'_>>,
    ) -> Result<u64, SandboxStoreError>
    where
        S: SandboxReconciliationStore + SandboxMaintenanceStore + ?Sized,
        Placement: Send + Sync,
    {
        match *phase {
            Phase::PlatformSpend => {
                // Once per sweep; a closure entered here alerts from the one
                // writer whose guarded update inserted it.
                self.platform_stop = ports
                    .platform_schedule
                    .stop(ports.platform_spend, now)
                    .await;
                *phase = Phase::Policy;
                return Ok(1);
            }
            Phase::Policy => {
                // An unavailable pause policy still fails the sweep closed.
                if !self.platform_stop {
                    automatic_pause_threshold(ports.policy, now).await?;
                }
                *phase = Phase::Candidates;
            }
            Phase::Candidates => {
                if self.candidates_finished {
                    *phase = Phase::Complete;
                } else {
                    let page = if let Some(scope) = scope {
                        ports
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
                        ports
                            .store
                            .sandbox_maintenance_candidates(&self.candidate_page)
                            .await?
                    };
                    let ids = page.items.iter().map(SandboxId::as_str).collect::<Vec<_>>();
                    maintenance_page(
                        self.candidate_page.cursor.as_deref(),
                        &ids,
                        self.candidate_page.limit,
                        page.next.as_deref(),
                    )
                    .map_err(|reason| match reason {
                        MaintenancePageRefusal::Unordered => {
                            corrupt("maintenance candidate scan is not strictly ordered")
                        }
                        MaintenancePageRefusal::InvalidContinuation => {
                            corrupt("maintenance candidate scan did not advance")
                        }
                    })?;
                    let visited = page.items.len() as u64;
                    self.candidates_finished = page.next.is_none();
                    self.candidate_page.cursor = page.next;
                    self.candidates = page.items.into();
                    *phase = maintenance_candidate_phase(self.candidates.len());
                    return Ok(visited);
                }
            }
            Phase::Profiles => {
                let id = self
                    .candidates
                    .front()
                    .expect("candidate is retained until admission finishes");
                let held = ports.binding_holds.contains(id.as_str());
                let manual = held && ports.binding_holds.allows_manual_update(id);
                let own_only = held && !manual && ports.binding_holds.has_own_hold_only(id);
                match maintenance_profile_route(held, manual, own_only) {
                    MaintenanceProfileRoute::ManualUpdate => {
                        *phase = Phase::ManualUpdate;
                        return Ok(0);
                    }
                    MaintenanceProfileRoute::Skip => {
                        self.next_candidate(phase);
                        return Ok(0);
                    }
                    MaintenanceProfileRoute::Reconcile => {}
                }
                (ports.check_current)(id)?;
                // Pinned Agents are configuration, not inactivity maintenance.
                // Pause admits only a complete roster, so reconcile it under
                // every pause policy.
                if let Some(agents) = ports.profile_agents {
                    if agents.reconcile_profile_agents(id).await.is_err() {
                        tracing::warn!(parent: None, phase = "profiles", reason = "unavailable", "automatic profile agent reconciliation failed");
                    }
                }
                *phase = Phase::ManualUpdate;
                return Ok(1);
            }
            Phase::ManualUpdate => {
                if self.skip_held_candidate_for_manual_update(phase, ports.binding_holds) {
                    return Ok(0);
                }
                // A platform spend stop defers managed runtime updates: their
                // rotation starts a runtime even on a paused Sandbox, and an
                // outstanding one would keep the candidate from the pause.
                // They run again after the lift (decision 26).
                let spend_stop = ports
                    .platform_schedule
                    .stop(ports.platform_spend, now)
                    .await;
                *phase = maintenance_update_phase(spend_stop);
                if matches!(*phase, Phase::IdlePause) {
                    return Ok(0);
                }
                let id = self
                    .candidates
                    .front()
                    .expect("candidate is retained until admission finishes");
                let consumed = ports.reconcile_runtime_update(id, now).await?;
                if maintenance_try_inactivity(consumed) {
                    *phase = Phase::IdlePause;
                } else {
                    self.next_candidate(phase);
                }
                return Ok(1);
            }
            Phase::IdlePause => {
                if self.skip_held_candidate(phase, ports.binding_holds) {
                    return Ok(0);
                }
                // A sweep can yield or retry after policy changes. Never carry
                // enablement, grace or a threshold across an admission attempt.
                // A platform spend stop is a platform action, not inactivity.
                // Re-read per candidate (cached per interval): a lift mid-sweep
                // must not keep pausing with the platform notice.
                self.platform_stop = ports
                    .platform_schedule
                    .stop(ports.platform_spend, now)
                    .await;
                let threshold = if self.platform_stop {
                    None
                } else {
                    automatic_pause_threshold(ports.policy, now).await?
                };
                let (pause_after_seconds, cause) =
                    match maintenance_pause(self.platform_stop, threshold) {
                        MaintenancePause::SpendStop => (0, InactivityPauseCause::PlatformSpendStop),
                        MaintenancePause::Inactivity(threshold) => {
                            (threshold, InactivityPauseCause::Inactivity)
                        }
                        MaintenancePause::Disabled => {
                            // An unrelated candidate must not hide a later explicit update.
                            self.next_candidate(phase);
                            return Ok(0);
                        }
                    };
                let sandbox_id = self
                    .candidates
                    .front()
                    .expect("candidate is retained until admission finishes")
                    .clone();
                (ports.check_current)(&sandbox_id)?;
                let outcome = ports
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
                self.next_candidate(phase);
                return Ok(1);
            }
            Phase::Complete => {}
            _ => unreachable!("only maintenance phases reach the maintenance step"),
        }
        Ok(0)
    }

    // A binding refresh can introduce a hold while this candidate is retained
    // midway through maintenance. Recheck at every admission boundary.
    // formal: blocked — Observe the current binding hold before consuming the candidate. | BindingHolds | maintenance_hold_allows | a_platform_stop_defers_managed_runtime_updates_so_no_paused_sandbox_is_restarted
    fn skip_held_candidate(&mut self, phase: &mut Phase, holds: &BindingHolds) -> bool {
        let held = self
            .candidates
            .front()
            .is_some_and(|id| holds.contains(id.as_str()));
        if !maintenance_hold_allows(held, false, false) {
            self.next_candidate(phase);
            return true;
        }
        false
    }

    // formal: blocked — Keep hold reads lazy and pass the observed permissions to the exact manual route. | BindingHolds | maintenance_hold_allows | explicit_updates_defer_to_existing_worker_ownership
    fn skip_held_candidate_for_manual_update(
        &mut self,
        phase: &mut Phase,
        holds: &BindingHolds,
    ) -> bool {
        if self.candidates.front().is_some_and(|id| {
            if !holds.contains(id.as_str()) {
                return false;
            }
            let manual = holds.allows_manual_update(id);
            let own_only = !manual && holds.has_own_hold_only(id);
            !maintenance_hold_allows(true, manual, own_only)
        }) {
            self.next_candidate(phase);
            return true;
        }
        false
    }

    // formal: core — Pop the completed candidate, then select discovery or the next queued candidate. | maintenance_candidate_phase
    fn next_candidate(&mut self, phase: &mut Phase) {
        self.candidates.pop_front();
        *phase = maintenance_candidate_phase(self.candidates.len());
    }
}

// formal: blocked — Read the policy and its existing timed enablement before returning the same threshold. | SandboxPolicySource | maintenance_inactivity_threshold | explicit_updates_scan_past_unrelated_and_automatic_rows_when_auto_pause_is_off_or_in_grace
async fn automatic_pause_threshold(
    source: &dyn SandboxPolicySource,
    now: SystemTime,
) -> Result<Option<u64>, SandboxStoreError> {
    let policy = source.current_sandbox_policy().await.map_err(|_| {
        SandboxStoreError::Unavailable("sandbox maintenance policy is unavailable".into())
    })?;
    let enabled = source
        .automatic_pause_allowed(&rfc3339_at(now))
        .await
        .map_err(|_| {
            SandboxStoreError::Unavailable(
                "automatic pause enablement policy is unavailable".into(),
            )
        })?;
    if !enabled {
        tracing::debug!(parent: None,
            "automatic sandbox pause is disabled or within its enablement grace period"
        );
    }
    Ok(maintenance_inactivity_threshold(
        enabled,
        policy.inactivity_pause_after_seconds,
    ))
}

// formal: no decision — Preserve the detail of the Store corruption report.
fn corrupt(detail: &str) -> SandboxStoreError {
    SandboxStoreError::Corrupt(detail.to_owned())
}
