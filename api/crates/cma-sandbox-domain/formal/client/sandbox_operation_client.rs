use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::sandbox_operation::*;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

pub fn check_sandbox_operation(status: SandboxStatus, kind: MajorOpKind) {
    let holds = operation_owns_work(status, kind);
    let settled = operation_owns_work(SandboxStatus::Active, MajorOpKind::UpdateSandboxImage);
    assert(!settled); // checks sandbox_operation_owns_work with sandbox_operation_client::check_sandbox_operation in sandbox_operation::only_current_lifecycle_keeps_the_matching_operation
    assert(holds ==> !(status is Active || status is Paused || status is Failed || status is Retired));
    let provision = operation_owns_work(SandboxStatus::Provisioning, MajorOpKind::ClaimPreparedSandbox);
    let revive = operation_owns_work(SandboxStatus::Reviving, MajorOpKind::ReviveSandbox);
    let wrong = operation_owns_work(SandboxStatus::Reviving, MajorOpKind::UpdateSandboxImage);
    assert(provision && revive && !wrong);
}

pub fn check_runtime_loss(named: u64, revision: u64) {
    let own = |named: u64| -> (same: bool) ensures same == (named != 3), { named != 3 };
    let never = |named: u64| -> (same: bool) requires false, { true };
    let any = runtime_loss_revive(MajorOpKind::ReviveSandbox, Some(named), revision, own);
    let unnamed = runtime_loss_revive(MajorOpKind::ReviveSandbox, None, revision, never);
    let other = runtime_loss_revive(MajorOpKind::PauseSandbox, Some(revision), revision, own);
    let ghost exact = any == (named <= revision && named != 3) && !unnamed && !other;
    assert(exact); // checks runtime_loss_revive_rule with sandbox_operation_client::check_runtime_loss in sandbox_operation::only_a_canonical_revive_repairs_a_lost_runtime
}

/// The same inputs have one answer.
proof fn runtime_loss_revive_has_one_answer<F: FnOnce(u64) -> bool>(
    kind: MajorOpKind, named: Option<u64>, revision: u64, canonical: F, one: bool, other: bool,
)
    requires
        named matches Some(named) ==> canonical_has_one_answer(canonical, named),
        runtime_loss_revive_rule(kind, named, revision, canonical, one),
        runtime_loss_revive_rule(kind, named, revision, canonical, other),
    ensures
        one == other,
{
}

} // verus!
