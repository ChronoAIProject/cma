use super::{ProviderRequest, Sandbox};
use crate::sandbox_origin::SandboxOrigin;
use crate::status::SandboxStatus;
use crate::OpExecPhase;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("workspace_admission_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceAdmissionKind {
    Manual,
    SandboxProfile,
    Trigger,
    Lifecycle,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl WorkspaceAdmissionKind {
    /// Status used by the persistence caller for the selected admission kind.
    #[cfg_attr(verus_keep_ghost, verus_spec(status => ensures workspace_admission_status_rule(self, status)))]
    pub const fn allowed_status(self) -> SandboxStatus {
        match self {
            Self::Manual | Self::Trigger | Self::Lifecycle => SandboxStatus::Active,
            Self::SandboxProfile => SandboxStatus::Provisioning,
        }
    }
}

impl WorkspaceAdmissionKind {
    // formal: core — Route the retained fields through the proved admission and its selected existing rule. | sandbox::workspace_admission::workspace_admission_route, creation_admission_rules::creation_admission_allowed, workspace_bootstrap::lifecycle_bootstrap_allows
    pub fn accepts<Request: ProviderRequest>(self, sandbox: &Sandbox<Request>) -> bool {
        let phase = sandbox.in_flight_operation().map(|lease| lease.phase);
        match workspace_admission_route(
            self,
            sandbox.status,
            sandbox.lifecycle.checkpoint_capture.is_some(),
            &sandbox.origin,
            sandbox.runtime.is_some(),
            phase,
        ) {
            WorkspaceAdmissionRoute::Ordinary => sandbox.accepts_creation_admission(),
            WorkspaceAdmissionRoute::Lifecycle(operation_id) => {
                sandbox.accepts_lifecycle_bootstrap(operation_id)
            }
            WorkspaceAdmissionRoute::Profile(allowed) => allowed,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceAdmissionRoute<'a> {
    Ordinary,
    Lifecycle(&'a str),
    Profile(bool),
}

/// Select the existing creation or lifecycle decision, or decide a plain profile admission.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures workspace_admission_route_rule(kind, status, capture_held, origin, runtime_present, phase, route)))]
pub fn workspace_admission_route(
    kind: WorkspaceAdmissionKind,
    status: SandboxStatus,
    capture_held: bool,
    origin: &SandboxOrigin,
    runtime_present: bool,
    phase: Option<OpExecPhase>,
) -> WorkspaceAdmissionRoute<'_> {
    match kind {
        WorkspaceAdmissionKind::Manual
        | WorkspaceAdmissionKind::Trigger
        | WorkspaceAdmissionKind::Lifecycle => WorkspaceAdmissionRoute::Ordinary,
        WorkspaceAdmissionKind::SandboxProfile if capture_held => {
            WorkspaceAdmissionRoute::Profile(false)
        }
        WorkspaceAdmissionKind::SandboxProfile => match origin {
            SandboxOrigin::Lifecycle { operation_id } => {
                WorkspaceAdmissionRoute::Lifecycle(operation_id)
            }
            _ => WorkspaceAdmissionRoute::Profile(
                matches!(status, SandboxStatus::Provisioning)
                    && runtime_present
                    && matches!(phase, Some(OpExecPhase::Executing)),
            ),
        },
    }
}
