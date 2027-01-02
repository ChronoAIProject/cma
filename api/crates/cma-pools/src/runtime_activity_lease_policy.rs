//! Qualify the numbered operation lease retained in a runtime activity record.

use cma_sandbox_domain::lease::MajorOpKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_activity_lease_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ActivityLeaseSubject {
    Sandbox,
    Agent,
    Workspace,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures runtime_activity_lease_kind_rule(subject, kind, allowed),
))]
pub fn runtime_activity_lease_kind_allowed(
    subject: ActivityLeaseSubject,
    kind: MajorOpKind,
) -> bool {
    match subject {
        ActivityLeaseSubject::Sandbox => matches!(
            kind,
            MajorOpKind::ClaimPreparedSandbox
                | MajorOpKind::ProvisionSandbox
                | MajorOpKind::PauseSandbox
                | MajorOpKind::ReviveSandbox
                | MajorOpKind::UpdateSandboxImage
                | MajorOpKind::RetireSandbox
        ),
        ActivityLeaseSubject::Agent => matches!(
            kind,
            MajorOpKind::StartAgent
                | MajorOpKind::Turn
                | MajorOpKind::StopAgent
                | MajorOpKind::RestartAgent
                | MajorOpKind::DeleteAgent
                | MajorOpKind::PauseSandbox
                | MajorOpKind::ReviveSandbox
                | MajorOpKind::UpdateSandboxImage
        ),
        ActivityLeaseSubject::Workspace => {
            matches!(
                kind,
                MajorOpKind::CreateWorkspace | MajorOpKind::RemoveWorkspace
            )
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures runtime_activity_lease_bounds_rule(current, originating, until_ms, deadline_ms, valid),
))]
pub fn valid_runtime_activity_lease_bounds(
    current: u64,
    originating: u64,
    until_ms: i64,
    deadline_ms: i64,
) -> bool {
    originating > 0 && originating <= current && until_ms >= 0 && deadline_ms >= 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures runtime_activity_lease_admission_rule(subject, kind, current, originating, until_ms, deadline_ms, valid),
))]
pub fn valid_runtime_activity_lease(
    subject: ActivityLeaseSubject,
    kind: MajorOpKind,
    current: u64,
    originating: u64,
    until_ms: i64,
    deadline_ms: i64,
) -> bool {
    runtime_activity_lease_kind_allowed(subject, kind)
        && valid_runtime_activity_lease_bounds(current, originating, until_ms, deadline_ms)
}
