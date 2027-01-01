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

/// The name of a Revive at a revision that was reached has one judgement.
#[verifier::prophetic]
pub open spec fn runtime_loss_answers<F: FnOnce(u64) -> bool>(
    kind: MajorOpKind, named: Option<u64>, revision: u64, canonical: F,
) -> bool {
    kind is ReviveSandbox && named is Some && named->0 <= revision ==> canonical.requires((named->0,))
        && !(canonical.ensures((named->0,), true) && canonical.ensures((named->0,), false))
}

} // verus!
