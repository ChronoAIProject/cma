//! Durable, owner-visible requests to replace runtime software on the same home.
use cma_sandbox_domain::home_recovery::retained_runtime;
use cma_sandbox_domain::runtime_image::{admitted_update_target, UpdateRequest};
use serde::{Deserialize, Serialize};

use super::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use super::runtime_history_rules::{
    legacy_settled_update, open_runtime_update, optional_update_time_valid,
    runtime_update_end_valid, runtime_update_header, runtime_update_settled,
    runtime_update_terminal, runtime_update_version_valid, LegacySettledUpdate,
};
use super::{
    Agent, AgentStatus, RuntimeBinding, Sandbox, SandboxModelError, SandboxStatus, TypedFailure,
};
use crate::seconds_from_rfc3339;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxRuntimeUpdateState {
    pub checked_at: String,
    pub observed_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<SandboxRuntimeUpdateRequest>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxRuntimeUpdateRequest {
    pub target_version: String,
    pub requested_at: String,
    pub automatic: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<TypedFailure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retained_transition: Option<Box<super::RetainedRuntimeTransition>>,
}

impl SandboxRuntimeUpdateRequest {
    // formal: open — Read the completed and failed timestamps of the retained update. | Stored update request | runtime_history_rules::runtime_update_terminal settles either exact optional timestamp. | sandbox::runtime_update_settled_rollback_tests::failed_at_validation_matrix_enforces_terminal_failure_invariants
    pub fn is_terminal(&self) -> bool {
        runtime_update_terminal(self.completed_at.as_deref(), self.failed_at.as_deref())
    }
}

impl SandboxRuntimeUpdateState {
    // formal: open — Validate the saved observation before any request, then check its time and terminal shape. | RFC3339 parser and stored request | runtime_history_rules::{runtime_update_header,optional_update_time_valid,runtime_update_end_valid} keep the original refusal and parse order. | sandbox::runtime_update_settled_rollback_tests::failed_at_validation_matrix_enforces_terminal_failure_invariants
    pub(super) fn validate(&self) -> Result<(), SandboxModelError> {
        let observed = runtime_update_header(
            seconds_from_rfc3339(&self.checked_at),
            &self.observed_version,
        )
        .ok_or_else(invalid)?;
        if !valid_version(observed) {
            return Err(invalid());
        }
        if let Some(request) = &self.request {
            if !valid_version(&request.target_version)
                || seconds_from_rfc3339(&request.requested_at).is_none()
                || [
                    request.started_at.as_deref(),
                    request.completed_at.as_deref(),
                    request.failed_at.as_deref(),
                ]
                .into_iter()
                .any(|at| !optional_update_time_valid(at.map(seconds_from_rfc3339)))
                || !runtime_update_end_valid(
                    request.started_at.is_some(),
                    request.completed_at.is_some(),
                    request.failed_at.is_some(),
                    request.failure.is_some(),
                )
            {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

impl Sandbox {
    /// Admit the same-image Revive and remember the exact requested image for
    /// a separate UpdateSandboxImage operation after the Sandbox is Active.
    pub fn begin_revive_with_followup_update(
        &mut self,
        target: String,
        at: String,
        lease: ActiveOpLease,
    ) -> Result<(), SandboxModelError> {
        if !self.supports_retained_runtime_update()
            || self.requires_retained_runtime_transition()
            || self.pending_followup_update().is_some()
            || self
                .retained_runtime_binding()
                .is_none_or(|runtime| runtime.runtime_version == target)
        {
            return Err(SandboxModelError::invalid_value(
                "sandbox.pending_followup_update",
            ));
        }
        let mut next = self.clone();
        next.begin_revive(at, lease)?;
        next.hydrate_pending_followup_update(Some(target))?;
        next.validate()?;
        *self = next;
        Ok(())
    }

    // formal: blocked — Select the current binding before the suspended one. | cross-crate call | Pass the actual current and suspended bindings to cma_sandbox_domain::home_recovery::retained_runtime in that order. | sandbox::launch_service_tests::launch_revive_binds_created_and_reused_origins_and_uses_trigger_cause
    pub fn retained_runtime_binding(&self) -> Option<&RuntimeBinding> {
        retained_runtime(
            self.runtime.as_ref(),
            self.lifecycle.suspended_runtime.as_deref(),
        )
    }

    pub fn supports_retained_runtime_update(&self) -> bool {
        self.has_managed_runtime_image()
            && self.lifecycle.home.as_ref().is_some_and(|home| {
                !home.released
                    && home.retained_native_claim().is_some()
                    && home
                        .attachment()
                        .is_some_and(|attachment| attachment.request.policy.is_native_vct())
            })
            && self.retained_runtime_binding().is_some()
    }

    /// Once a scoped startup policy has been applied, changing its image or
    /// policy requires another scoped retained transition on the same home.
    pub fn requires_retained_runtime_transition(&self) -> bool {
        self.lifecycle.retained_startup_policy.is_some()
    }

    pub fn runtime_update_request(&self) -> Option<&SandboxRuntimeUpdateRequest> {
        self.lifecycle
            .runtime_update
            .as_ref()
            .and_then(|state| state.request.as_ref())
    }

    // formal: open — Respect the terminal result or the original legacy rollback marker. | Sandbox history | runtime_history_rules::legacy_settled_update consumes the original status, operation and request state. | sandbox::runtime_update_settled_rollback_tests::unverified_legacy_row_stays_blocked_and_verified_marker_fails_closed
    pub fn runtime_update_request_is_settled(&self) -> bool {
        runtime_update_settled(self.runtime_update_request().map(|request| {
            let terminal = request.is_terminal();
            let legacy = !terminal
                && legacy_settled_update(LegacySettledUpdate {
                    rollback_settled: self.lifecycle.settled_rollback_update,
                    status: self.status,
                    has_operation: self.in_flight_operation().is_some(),
                    started: request.started_at.is_some(),
                    has_failure: request.failure.is_some(),
                    has_retained_transition: request.retained_transition.is_some(),
                });
            (terminal, legacy)
        }))
    }

    // formal: open — Return the originally recorded update only while it is unsettled. | Stored update request | runtime_history_rules::open_runtime_update preserves the actual retained reference. | sandbox::runtime_update_settled_rollback_tests::unverified_legacy_row_stays_blocked_and_verified_marker_fails_closed
    pub fn open_runtime_update_request(&self) -> Option<&SandboxRuntimeUpdateRequest> {
        open_runtime_update(self.runtime_update_request_is_settled(), || {
            self.runtime_update_request()
        })
    }

    pub fn fail_followup_runtime_update(&mut self, failure: TypedFailure, at: String) {
        let Some(target) = self.pending_followup_update().map(str::to_owned) else {
            return;
        };
        let Some(request) = self
            .lifecycle
            .runtime_update
            .as_mut()
            .and_then(|state| state.request.as_mut())
            .filter(|request| {
                request.target_version == target
                    && request.started_at.is_none()
                    && !request.is_terminal()
            })
        else {
            return;
        };
        request.started_at = Some(request.requested_at.clone());
        request.failure = Some(failure);
        request.failed_at = Some(at);
    }

    /// Only an admitted lifecycle operation can change the retained image.
    /// Ordinary recovery keeps the prior image unless an owner update was pinned.
    // formal: open — Return the original started update target under its rotating Image lease. | Persisted operation and request | cma_sandbox_domain::runtime_image::admitted_update_target checks the operation that can own Rotating and only its open request. | sandbox::runtime_update::validation_tests::admitted_target_needs_an_open_started_rotation
    pub fn admitted_runtime_update_target(&self) -> Option<&str> {
        admitted_update_target(
            self.status,
            self.operation_lease().map(|lease| lease.op_kind),
            self.runtime_update_request().map(|request| UpdateRequest {
                target: &request.target_version,
                started_at: request.started_at.as_deref(),
                completed_at: request.completed_at.as_deref(),
                failed_at: request.failed_at.as_deref(),
            }),
        )
    }

    /// Queueing does not stop a turn or alter runtime authority.
    pub fn request_runtime_update(
        &mut self,
        target: String,
        automatic: bool,
        at: String,
    ) -> Result<bool, SandboxModelError> {
        self.validate()?;
        if automatic
            || !self.has_managed_runtime_image()
            || self.requires_retained_runtime_transition()
            || !valid_version(&target)
            || seconds_from_rfc3339(&at).is_none()
        {
            return Err(invalid());
        }
        if let Some(request) = self.open_runtime_update_request() {
            if request.retained_transition.is_some() || request.target_version != target {
                return Err(invalid());
            }
            if request.failure.is_none() {
                return Ok(false);
            }
            // Retained scoped clearance authorizes the original attempt only.
            // An ordinary explicit retry cannot renew that activity admission.
            // Once rollback is required the store owns its continuation under
            // the original lease. An owner replay cannot renew that authority.
            return Err(invalid());
        }
        if self
            .retained_runtime_binding()
            .is_some_and(|binding| binding.runtime_version == target)
        {
            return Ok(false);
        }
        if !self.supports_retained_runtime_update()
            || !matches!(self.status, SandboxStatus::Active | SandboxStatus::Paused)
        {
            return Err(invalid());
        }
        self.lifecycle.settled_rollback_update = false;
        let state =
            self.lifecycle
                .runtime_update
                .get_or_insert_with(|| SandboxRuntimeUpdateState {
                    checked_at: at.clone(),
                    observed_version: target.clone(),
                    request: None,
                });
        state.request = Some(SandboxRuntimeUpdateRequest {
            target_version: target,
            requested_at: at.clone(),
            automatic,
            started_at: None,
            completed_at: None,
            failed_at: None,
            failure: None,
            retained_transition: None,
        });
        self.touch_runtime_update(at)?;
        Ok(true)
    }

    fn touch_runtime_update(&mut self, at: String) -> Result<(), SandboxModelError> {
        self.revision = self.revision.checked_add(1).ok_or_else(invalid)?;
        self.updated_at = at;
        self.validate()
    }

    /// Record failure under the exact admitted update without moving its deadline.
    /// A retained rollback marker without failure evidence can also be repaired.
    pub fn park_failed_runtime_update(
        &mut self,
        failure: TypedFailure,
        lease: &ActiveOpLease,
        at: String,
    ) -> Result<(), SandboxModelError> {
        if self.admitted_runtime_update_target().is_none()
            || self.in_flight_operation() != Some(lease)
            || (lease.phase == OpExecPhase::FencingRollback
                && self
                    .runtime_update_request()
                    .is_some_and(|request| request.failure.is_some()))
            || crate::seconds_from_rfc3339(&at).is_none()
        {
            return Err(invalid());
        }
        let mut next = self.clone();
        let mut rollback = lease.clone();
        rollback.phase = OpExecPhase::FencingRollback;
        next.hydrate_operation_lease(Some(rollback));
        next.work.reset_schedule(at.clone());
        next.lifecycle
            .runtime_update
            .as_mut()
            .and_then(|state| state.request.as_mut())
            .ok_or_else(invalid)?
            .failure = Some(failure);
        next.touch_runtime_update(at)?;
        *self = next;
        Ok(())
    }
}

/// Must be evaluated in the same transaction that fences every Agent.
/// Deleted publication already requires the owned worktree to be Removed;
/// retained turn and output-checkpoint fields are immutable terminal history.
pub fn runtime_update_agents_are_idle(agents: &[Agent]) -> bool {
    runtime_update_agents_are_idle_with(agents, |_| false)
}

pub(super) fn runtime_update_agents_are_idle_for(parent: &Sandbox, agents: &[Agent]) -> bool {
    runtime_update_agents_are_idle_with(agents, |agent| parked_by_pause(parent, agent))
}

fn parked_by_pause(parent: &Sandbox, child: &Agent) -> bool {
    let (Some(pause), Some(parked)) = (parent.operation_lease(), child.operation_lease()) else {
        return false;
    };
    let generation = parent
        .retained_runtime_binding()
        .and_then(|binding| binding.provision_generation);
    // Op 6 uses a fresh fence on each Agent. A parent takeover can change
    // its member and fence while preserving the operation ID and deadline.
    parent.status == SandboxStatus::Paused
        && pause.op_kind == MajorOpKind::PauseSandbox
        && pause.phase == OpExecPhase::Executing
        && child.status == AgentStatus::Paused
        && child.sandbox_id == parent.id
        && child.owner == parent.owner
        // Agent restarts advance the conversation independently. Revive
        // advances it once more, so the current boot is a lower bound.
        && generation
            .zip(child.conversation.runtime_generation)
            .is_some_and(|(boot, turn)| boot > 0 && turn >= boot && turn < u64::MAX)
        && parked.op_kind == pause.op_kind
        && parked.op_id == pause.op_id
        && parked.phase == OpExecPhase::Executing
        && parked.deadline_at_ms == pause.deadline_at_ms
        && parked.op_fence > 0
        && parked.op_fence == parked.originating_fence()
        && parked.op_fence == child.operation_fence()
}

fn runtime_update_agents_are_idle_with(
    agents: &[Agent],
    is_settled_lease: impl Fn(&Agent) -> bool,
) -> bool {
    agents.iter().all(|agent| {
        // Deletion preserves the interrupted turn as history. Once deletion
        // and cleanup finish, that historical sequence cannot be dispatched.
        // Keep every real queue, operation, lease and cleanup fence below.
        let deleted = agent.status == AgentStatus::Deleted;
        matches!(
            agent.status,
            AgentStatus::Ready
                | AgentStatus::Paused
                | AgentStatus::Stopped
                | AgentStatus::Failed
                | AgentStatus::Deleted
        ) && (!deleted
            || (agent
                .deleted_at
                .as_deref()
                .and_then(seconds_from_rfc3339)
                .is_some()))
            && (deleted || agent.conversation.active_turn.is_none())
            && agent
                .conversation
                .operation
                .as_ref()
                .is_none_or(|op| !op.blocks_dispatch())
            && agent.conversation.queued_messages.is_empty()
            && (agent.work.is_settled()
                || (is_settled_lease(agent) && agent.work.is_settled_except_operation_lease()))
            && agent.work.lease.is_none()
            && agent.requested_stop_reason.is_none()
    })
}

pub(super) fn valid_version(value: &str) -> bool {
    runtime_update_version_valid(value)
}
fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.runtime_update")
}

#[cfg(test)]
mod validation_tests {
    use super::*;
    use crate::sandbox::runtime_update_lifecycle_tests::{admit, image};
    use crate::sandbox::runtime_update_test_support::native;

    #[test]
    fn admitted_target_needs_an_open_started_rotation() {
        let mut sandbox = native();
        admit(&mut sandbox);
        let target = image('b');
        assert_eq!(
            sandbox.admitted_runtime_update_target(),
            Some(target.as_str())
        );
        let mut unstarted = sandbox.clone();
        unstarted
            .lifecycle
            .runtime_update
            .as_mut()
            .unwrap()
            .request
            .as_mut()
            .unwrap()
            .started_at = None;
        assert!(unstarted.admitted_runtime_update_target().is_none());
        let mut terminal = sandbox.clone();
        terminal
            .lifecycle
            .runtime_update
            .as_mut()
            .unwrap()
            .request
            .as_mut()
            .unwrap()
            .failed_at = Some("fixture-stamp".into());
        assert!(terminal.admitted_runtime_update_target().is_none());
        let mut other_kind = sandbox.operation_lease().unwrap().clone();
        other_kind.op_kind = MajorOpKind::PauseSandbox;
        sandbox.hydrate_operation_lease(Some(other_kind));
        assert!(sandbox.admitted_runtime_update_target().is_none());
    }
}
