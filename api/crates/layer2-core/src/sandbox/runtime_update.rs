//! Durable, owner-visible requests to replace runtime software on the same home.
use serde::{Deserialize, Serialize};

use super::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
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
    pub fn is_terminal(&self) -> bool {
        self.completed_at.is_some() || self.failed_at.is_some()
    }
}

impl SandboxRuntimeUpdateState {
    pub(super) fn validate(&self) -> Result<(), SandboxModelError> {
        if seconds_from_rfc3339(&self.checked_at).is_none()
            || !valid_version(&self.observed_version)
        {
            return Err(invalid());
        }
        if let Some(request) = &self.request {
            if !valid_version(&request.target_version)
                || seconds_from_rfc3339(&request.requested_at).is_none()
                || [
                    &request.started_at,
                    &request.completed_at,
                    &request.failed_at,
                ]
                .into_iter()
                .flatten()
                .any(|at| seconds_from_rfc3339(at).is_none())
                || (request.completed_at.is_some()
                    && (request.started_at.is_none()
                        || request.failure.is_some()
                        || request.failed_at.is_some()))
                || (request.failed_at.is_some()
                    && (request.started_at.is_none()
                        || request.failure.is_none()
                        || request.completed_at.is_some()))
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

    pub fn retained_runtime_binding(&self) -> Option<&RuntimeBinding> {
        self.runtime
            .as_ref()
            .or(self.lifecycle.suspended_runtime.as_deref())
    }

    /// An original native image records its bootstrap in the Home claim. An
    /// image replacement establishes its own evidence on verified publication.
    pub fn require_sandbox_epoch_receiver(&self) -> Result<(), super::store::SandboxStoreError> {
        let Some(home) = self.lifecycle.home.as_deref() else {
            return Ok(());
        };
        let image = if let Some(pool) = home.native_pool.as_deref() {
            &pool.request.pool.spec.image
        } else if let Some(claim) = home.retained_native_claim() {
            &claim.request.pool.spec.image
        } else if home.request.policy.is_native_vct() {
            return Err(super::store::SandboxStoreError::SandboxReceiverContractMismatch);
        } else {
            return Ok(());
        };
        let current = self
            .retained_runtime_binding()
            .map_or(image.uri.as_str(), |binding| {
                binding.runtime_version.as_str()
            });
        if current == image.uri {
            if image
                .labels
                .get(layer3_adapter::runtime_bootstrap::RUNTIME_BOOTSTRAP_LABEL)
                .is_some_and(|label| {
                    label == layer3_adapter::runtime_versions::RUNTIME_BOOTSTRAP_VERSION_LABEL
                })
            {
                return Ok(());
            }
        } else if self.lifecycle.confirmed_epoch_receiver_image.as_deref() == Some(current) {
            return Ok(());
        }
        Err(super::store::SandboxStoreError::SandboxReceiverContractMismatch)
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

    pub fn runtime_update_request_is_settled(&self) -> bool {
        let Some(request) = self.runtime_update_request() else {
            return true;
        };
        request.is_terminal()
            || (self.lifecycle.settled_rollback_update
                && matches!(self.status, SandboxStatus::Active | SandboxStatus::Paused)
                && self.in_flight_operation().is_none()
                && request.started_at.is_some()
                && request.failure.is_some()
                && request.retained_transition.is_none())
    }

    pub fn open_runtime_update_request(&self) -> Option<&SandboxRuntimeUpdateRequest> {
        (!self.runtime_update_request_is_settled())
            .then(|| self.runtime_update_request())
            .flatten()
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
    pub fn admitted_runtime_update_target(&self) -> Option<&str> {
        if self.status != SandboxStatus::Rotating || self.in_flight_operation().is_none() {
            return None;
        }
        self.open_runtime_update_request()
            .filter(|request| request.started_at.is_some())
            .map(|request| request.target_version.as_str())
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

impl SandboxStatus {
    pub fn runtime_update_blocked_reason(self) -> Option<&'static str> {
        Some(match self {
        Self::Provisioning => "Runtime updates are unavailable while the Sandbox is provisioning.",
        Self::Pausing => "Runtime updates are unavailable while the Sandbox is pausing.",
        Self::Reviving => "Runtime updates are unavailable while the Sandbox is resuming.",
        Self::Rotating => "Runtime updates are unavailable during Sandbox runtime rotation.",
        Self::Failed => "Runtime updates are blocked by the Sandbox failure. Open Technical details for the reported failure.",
        Self::Retiring => "The Sandbox is retiring. Runtime updates are unavailable.",
        Self::Retired => "The Sandbox is retired. Runtime updates are unavailable.",
        Self::Active | Self::Paused => return None,
    })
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
        && generation.is_some()
        && child.conversation.runtime_generation == generation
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
    !value.trim().is_empty() && value.len() <= 512 && !value.chars().any(char::is_control)
}
fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.runtime_update")
}
