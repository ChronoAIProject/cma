//! Match a stored operation to the Sandbox state that can hold its work.

use crate::lease::MajorOpKind;
use crate::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_operation_spec.rs");

/// A settled operation may still be stored after the Sandbox stops owning it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_operation_owns_work(status, kind, result)))]
pub fn operation_owns_work(status: SandboxStatus, kind: MajorOpKind) -> bool {
    match status {
        SandboxStatus::Provisioning => {
            matches!(
                kind,
                MajorOpKind::ClaimPreparedSandbox | MajorOpKind::ProvisionSandbox
            )
        }
        SandboxStatus::Pausing => matches!(kind, MajorOpKind::PauseSandbox),
        SandboxStatus::Reviving => matches!(kind, MajorOpKind::ReviveSandbox),
        SandboxStatus::Rotating => matches!(kind, MajorOpKind::UpdateSandboxImage),
        SandboxStatus::Retiring => matches!(kind, MajorOpKind::RetireSandbox),
        SandboxStatus::Active
        | SandboxStatus::Paused
        | SandboxStatus::Failed
        | SandboxStatus::Retired => false,
    }
}

/// Rule — Only a Revive repairs the loss of a runtime. Its name must be the canonical one of this Sandbox at a revision that was already reached.
#[cfg_attr(verus_keep_ghost, verus_spec(lost =>
    requires named matches Some(named) ==> canonical_has_one_answer(canonical, named),
    ensures runtime_loss_revive_rule(kind, named, revision, canonical, lost)
))]
pub fn runtime_loss_revive(
    kind: MajorOpKind,
    named: Option<u64>,
    revision: u64,
    canonical: impl FnOnce(u64) -> bool,
) -> bool {
    match (kind, named) {
        (MajorOpKind::ReviveSandbox, Some(named)) if named <= revision => canonical(named),
        _ => false,
    }
}
