use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{
    AgentStatus, Sandbox, SandboxLifecycleBlocker, SandboxStatus, WorkspaceStatus,
};
use serde::Serialize;
use utoipa::openapi::schema::{Object, ObjectBuilder, Type};
use utoipa::ToSchema;

pub(in crate::rest) const SANDBOX_STATUSES: [SandboxStatus; 9] = [
    SandboxStatus::Provisioning,
    SandboxStatus::Active,
    SandboxStatus::Pausing,
    SandboxStatus::Paused,
    SandboxStatus::Reviving,
    SandboxStatus::Rotating,
    SandboxStatus::Retiring,
    SandboxStatus::Failed,
    SandboxStatus::Retired,
];
pub(in crate::rest) const WORKSPACE_STATUSES: [WorkspaceStatus; 5] = [
    WorkspaceStatus::Preparing,
    WorkspaceStatus::Ready,
    WorkspaceStatus::Removing,
    WorkspaceStatus::Failed,
    WorkspaceStatus::Removed,
];
pub(in crate::rest) const AGENT_STATUSES: [AgentStatus; 11] = [
    AgentStatus::Starting,
    AgentStatus::Ready,
    AgentStatus::Working,
    AgentStatus::WaitingApproval,
    AgentStatus::Paused,
    AgentStatus::Stopping,
    AgentStatus::Stopped,
    AgentStatus::Restarting,
    AgentStatus::Deleting,
    AgentStatus::Failed,
    AgentStatus::Deleted,
];

fn status_schema(names: impl IntoIterator<Item = &'static str>) -> Object {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .enum_values(Some(names))
        .build()
}

pub(super) fn sandbox_status_schema() -> Object {
    status_schema(SANDBOX_STATUSES.map(SandboxStatus::as_str))
}

pub(super) fn workspace_status_schema() -> Object {
    status_schema(WORKSPACE_STATUSES.map(WorkspaceStatus::as_str))
}

pub(super) fn agent_status_schema() -> Object {
    status_schema(AGENT_STATUSES.map(AgentStatus::as_str))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SandboxLifecycleReason {
    NotActive,
    NotPaused,
    WorkInProgress,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct SandboxLifecycleEligibilityView {
    pub allowed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(inline)]
    pub reason: Option<SandboxLifecycleReason>,
}

impl From<Result<(), SandboxLifecycleBlocker>> for SandboxLifecycleEligibilityView {
    fn from(value: Result<(), SandboxLifecycleBlocker>) -> Self {
        Self {
            allowed: value.is_ok(),
            reason: value.err().map(|blocker| match blocker {
                SandboxLifecycleBlocker::NotActive => SandboxLifecycleReason::NotActive,
                SandboxLifecycleBlocker::NotPaused => SandboxLifecycleReason::NotPaused,
                _ => SandboxLifecycleReason::WorkInProgress,
            }),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SandboxLifecycleOperationKind {
    ClaimPreparedSandbox,
    ProvisionSandbox,
    PauseSandbox,
    ReviveSandbox,
    UpdateSandboxImage,
    RetireSandbox,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SandboxLifecycleExecutionPhase {
    Executing,
    FencingRollback,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct SandboxLifecycleOperationView {
    #[schema(min_length = 1)]
    pub op_id: String,
    #[schema(inline)]
    pub op_kind: SandboxLifecycleOperationKind,
    #[schema(inline)]
    pub phase: SandboxLifecycleExecutionPhase,
}

impl SandboxLifecycleOperationView {
    fn from_lease(lease: &ActiveOpLease) -> Option<Self> {
        use SandboxLifecycleOperationKind as Kind;

        let op_kind = match lease.op_kind {
            MajorOpKind::ClaimPreparedSandbox => Kind::ClaimPreparedSandbox,
            MajorOpKind::ProvisionSandbox => Kind::ProvisionSandbox,
            MajorOpKind::PauseSandbox => Kind::PauseSandbox,
            MajorOpKind::ReviveSandbox => Kind::ReviveSandbox,
            MajorOpKind::UpdateSandboxImage => Kind::UpdateSandboxImage,
            MajorOpKind::RetireSandbox => Kind::RetireSandbox,
            _ => return None,
        };
        let phase = match lease.phase {
            OpExecPhase::Executing => SandboxLifecycleExecutionPhase::Executing,
            OpExecPhase::FencingRollback => SandboxLifecycleExecutionPhase::FencingRollback,
        };
        Some(Self {
            op_id: lease.op_id.clone(),
            op_kind,
            phase,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct SandboxInterruptionView {
    #[schema(value_type = String)]
    pub cause: layer2_core::sandbox::SandboxInterruptionCause,
    pub detected_at: String,
    pub memory_limit_mib: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct SandboxLifecycleView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<SandboxLifecycleResultView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interruption: Option<SandboxInterruptionView>,
    pub pause: SandboxLifecycleEligibilityView,
    pub revive: SandboxLifecycleEligibilityView,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation: Option<SandboxLifecycleOperationView>,
}

impl From<&Sandbox> for SandboxLifecycleView {
    fn from(value: &Sandbox) -> Self {
        Self {
            result: layer2_core::sandbox::SandboxLifecycleResult::observe(
                value,
                None,
                std::time::SystemTime::now(),
                false,
            )
            .map(Into::into),
            interruption: value.lifecycle.interruption.as_ref().map(|interruption| {
                SandboxInterruptionView {
                    cause: interruption.cause,
                    detected_at: interruption.detected_at.clone(),
                    memory_limit_mib: interruption.memory_limit_mib,
                }
            }),
            pause: value.pause_eligibility().into(),
            revive: value.revive_eligibility().into(),
            operation: value
                .in_flight_operation()
                .and_then(SandboxLifecycleOperationView::from_lease),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct SandboxLifecycleResultView {
    #[schema(value_type = String)]
    pub state: layer2_core::sandbox::SandboxLifecycleResultState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result_due_at: Option<String>,
    pub continuing: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_slot_released: Option<bool>,
    #[schema(value_type = Vec<String>)]
    pub actions: Vec<layer2_core::sandbox::SandboxLifecycleAction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_after_seconds: Option<u64>,
}

impl From<layer2_core::sandbox::SandboxLifecycleResult> for SandboxLifecycleResultView {
    fn from(value: layer2_core::sandbox::SandboxLifecycleResult) -> Self {
        Self {
            state: value.state,
            code: value.code.map(Into::into),
            operation_id: value.operation_id,
            started_at: value.started_at,
            result_due_at: value.result_due_at,
            continuing: value.continuing,
            owner_slot_released: value.owner_slot_released,
            actions: value.actions,
            retry_after_seconds: value.retry_after_seconds,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::sandbox::SandboxStatus;
    use serde_json::{json, to_value};
    use utoipa::PartialSchema;

    #[test]
    fn public_operation_uses_current_status_and_hides_lease_custody() {
        let schema = to_value(SandboxLifecycleOperationView::schema()).unwrap();
        let properties = &schema["properties"];
        assert_eq!(properties.as_object().unwrap().len(), 3);
        assert_eq!(properties["op_id"]["minLength"], 1);
        let phases = [OpExecPhase::Executing, OpExecPhase::FencingRollback];
        assert_eq!(properties["phase"]["enum"], json!(phases));

        let mut sandbox = crate::rest::agents_tests::sandbox("sbx_projection", "owner");
        let mut kinds = Vec::new();
        for (status, kind) in [
            (
                SandboxStatus::Provisioning,
                MajorOpKind::ClaimPreparedSandbox,
            ),
            (SandboxStatus::Provisioning, MajorOpKind::ProvisionSandbox),
            (SandboxStatus::Pausing, MajorOpKind::PauseSandbox),
            (SandboxStatus::Reviving, MajorOpKind::ReviveSandbox),
            (SandboxStatus::Rotating, MajorOpKind::UpdateSandboxImage),
            (SandboxStatus::Retiring, MajorOpKind::RetireSandbox),
        ] {
            kinds.push(kind);
            let mut lease =
                ActiveOpLease::successor(None, "op-fixture".into(), kind, "worker".into(), 0)
                    .unwrap();
            sandbox.status = status;
            for phase in phases {
                lease.phase = phase;
                sandbox.hydrate_operation_lease(Some(lease.clone()));
                let before = SandboxLifecycleView::from(&sandbox);
                let operation = before.operation.unwrap();
                assert_eq!(
                    to_value(&operation).unwrap(),
                    json!({"op_id": "op-fixture", "op_kind": kind, "phase": phase})
                );
                let successor = lease
                    .take_over("successor".into(), lease.lease_until_ms)
                    .unwrap();
                assert!(successor.op_fence > lease.op_fence);
                let result = before.result.unwrap();
                assert_eq!(
                    result.operation_id.as_deref(),
                    Some(operation.op_id.as_str())
                );
                assert_eq!(result.started_at.as_deref(), Some("1970-01-01T00:00:00Z"));
                assert_eq!(
                    result.result_due_at.as_deref(),
                    Some("1970-01-01T00:01:30Z")
                );
                if status == SandboxStatus::Retiring {
                    let observed = layer2_core::sandbox::SandboxLifecycleResult::observe(
                        &sandbox,
                        Some("1970-01-01T00:00:10Z"),
                        std::time::SystemTime::now(),
                        false,
                    )
                    .unwrap();
                    assert_eq!(SandboxLifecycleResultView::from(observed), result);
                }
                sandbox.hydrate_operation_lease(Some(successor));
                let after = SandboxLifecycleView::from(&sandbox);
                assert_eq!(after.operation, Some(operation));
                assert_eq!(after.result, Some(result));
            }
            for settled in [
                SandboxStatus::Active,
                SandboxStatus::Paused,
                SandboxStatus::Failed,
                SandboxStatus::Retired,
            ] {
                sandbox.status = settled;
                assert!(SandboxLifecycleView::from(&sandbox).operation.is_none());
            }
            for other in [
                SandboxStatus::Provisioning,
                SandboxStatus::Pausing,
                SandboxStatus::Reviving,
                SandboxStatus::Rotating,
                SandboxStatus::Retiring,
            ] {
                if other != status {
                    sandbox.status = other;
                    assert!(SandboxLifecycleView::from(&sandbox).operation.is_none());
                }
            }
        }
        assert_eq!(properties["op_kind"]["enum"], json!(kinds));
    }
}
