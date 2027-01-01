//! Child controls of one Workspace removal: which control is due, and who holds it.
use cma_sandbox_domain::{lease::ActiveOpLease, status::WorkspaceStatus};
use layer2_core::sandbox::{
    store::{AgentControlTarget, SandboxStoreError},
    Agent, Sandbox,
};

use crate::agent_control_receipt::{ControlKind, ControlRequest};

pub mod rules;
use rules::{
    child_action, child_admitted, child_effect, offline_delete_allowed, operation_current,
    pending_control, pending_held, ChildPosition, StorageFailure,
};
pub use rules::{ChildStep, FailureRoute};

// formal: core — Compare the expected child with the stored one under its running removal. | Layer 2 Agent and control target | Copy both positions and observe the removal. | agent_workspace_control::rules::child_admitted
pub fn admits_child(
    target: &AgentControlTarget,
    agent: &Agent,
    workspace: WorkspaceStatus,
    removal: &ActiveOpLease,
) -> bool {
    let child = ChildPosition {
        expected: (target.expected_status, target.expected_revision),
        current: (agent.status, agent.revision),
        workspace,
    };
    child_admitted(&child, &removal.observe())
}

// formal: core — Require the stored Workspace to hold exactly this removal. | derived lease equality | Every field of both operations is compared. | agent_workspace_control::rules::operation_current
pub fn removal_current(stored: Option<&ActiveOpLease>, removal: &ActiveOpLease) -> bool {
    operation_current(stored, removal, |left, right| left == right)
}

// formal: core — Choose the next step of the removal with this child. | Layer 2 control request and Agent | Name the requested control with its reason, then select its step from both statuses. | agent_workspace_control::rules::child_step
pub fn child_step(request: &ControlRequest, sandbox: &Sandbox, agent: &Agent) -> ChildStep {
    let (kind, reason) = request.either(|stop| Some(stop.reason.as_str()), |_| None);
    rules::child_step(sandbox.status, agent.status, child_action(kind, reason))
}

// formal: core — Name the control that this Agent is running. | Layer 2 Agent | Borrow the requested reason. | agent_workspace_control::rules::pending_control
pub fn pending_kind(agent: &Agent) -> Option<ControlKind> {
    let requested = agent.requested_stop_reason.as_ref();
    pending_control(agent.status, requested.map(|reason| reason.as_str()))
}

// formal: core — Require the stored operation to run this control for the same Agent. | Layer 2 Agent and derived lease equality | Observe the stored operation and compare it with the one of the Agent. | agent_workspace_control::rules::pending_held
pub fn holds_pending(agent: &Agent, stored: &ActiveOpLease, kind: ControlKind) -> bool {
    pending_held(
        &stored.observe(),
        kind,
        agent.operation_lease(),
        stored,
        |left, right| left == right,
    )
}

// formal: core — Allow an offline Delete only over a home without a runtime. | Layer 2 Sandbox | Borrow the runtime and the attachment of the home. | agent_workspace_control::rules::offline_delete_allowed
pub fn offline_delete_ready(sandbox: &Sandbox, workspace_control: bool) -> bool {
    let home = sandbox.lifecycle.home.as_ref();
    let attachment = home.and_then(|home| home.attachment());
    offline_delete_allowed(
        workspace_control,
        sandbox.runtime.as_ref(),
        attachment.as_ref(),
    )
}

// formal: blocked — Name the kind of a storage error. | Layer 2 error type | The shared type is outside this proof; each kind keeps its own name. | workspace_control::a_removal_names_only_a_conflict_or_an_unavailable_store
pub fn storage_failure(error: &SandboxStoreError) -> StorageFailure {
    match error {
        SandboxStoreError::Conflict => StorageFailure::Conflict,
        SandboxStoreError::SandboxNotReady => StorageFailure::SandboxNotReady,
        SandboxStoreError::Unavailable(_) => StorageFailure::Unavailable,
        _ => StorageFailure::Other,
    }
}

// formal: core — Choose how the control reports a storage error. | Layer 2 error type | Name its kind. | agent_workspace_control::rules::offline_failure
pub fn offline_failure(error: &SandboxStoreError, workspace_control: bool) -> FailureRoute {
    rules::offline_failure(storage_failure(error), workspace_control)
}

// formal: core — Name the control of one child across every takeover of its removal. | Kit effect keys and Rust formatting | Derive the key from the original operation and keep its first 32 digits. | agent_workspace_control::rules::child_effect
pub fn child_control_id(removal: &ActiveOpLease, child: &str, kind: ControlKind) -> String {
    let key = removal
        .effect_keys(child)
        .supervisor_operation_key(child_effect(kind));
    format!("ctl_{}", &key.as_str()[..32])
}
