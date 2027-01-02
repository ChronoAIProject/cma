verus! {

pub open spec fn sandbox_operation_owns_work(
    status: SandboxStatus, kind: MajorOpKind, result: bool,
) -> bool {
    result == (
        (status is Provisioning && (kind is ClaimPreparedSandbox || kind is ProvisionSandbox))
        || (status is Pausing && kind is PauseSandbox)
        || (status is Reviving && kind is ReviveSandbox)
        || (status is Rotating && kind is UpdateSandboxImage)
        || (status is Retiring && kind is RetireSandbox)
    )
}


/// The caller may ask whether this revision is canonical, and the question has one answer.
#[verifier::prophetic]
pub open spec fn canonical_has_one_answer<F: FnOnce(u64) -> bool>(canonical: F, named: u64) -> bool {
    &&& canonical.requires((named,))
    &&& forall |one: bool, other: bool| #[trigger] canonical.ensures((named,), one) && #[trigger] canonical.ensures((named,), other)
        ==> one == other
}

#[verifier::prophetic]
pub open spec fn runtime_loss_revive_rule<F: FnOnce(u64) -> bool>(
    kind: MajorOpKind, named: Option<u64>, revision: u64, canonical: F, lost: bool,
) -> bool {
    let reached = kind is ReviveSandbox && named is Some && named->0 <= revision;
    if lost {
        reached && canonical.ensures((named->0,), true)
    } else {
        !reached || canonical.ensures((named->0,), false)
    }
}

} // verus!
