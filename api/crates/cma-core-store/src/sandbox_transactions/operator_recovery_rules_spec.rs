verus! {

pub open spec fn operator_recovery_step_rule(
    lease: Option<(MajorOpKind, &str, u64)>, operation: &str, write_fence: u64, sealed: bool, step: RecoveryStep,
) -> bool {
    let current = lease matches Some(held) && held.0 is RetireSandbox && held.1@ == operation@ && held.2 == write_fence;
    &&& (step is Conflict <==> !current)
    &&& (step is Replay <==> current && sealed)
}

pub open spec fn operator_admission_rule(facts: &OperatorAdmission<'_>, proved: bool) -> bool {
    proved == (facts.status is Retiring && facts.revision as int == facts.predecessor_revision as int + 1
        && facts.derived_operation@ == facts.admitted_operation@
        && facts.admitted_operation@ == facts.lease_operation@ && facts.admitted_fence == facts.lease_fence
        && !facts.expected_debts && !facts.no_effect_proofs)
}

/// The comparison has one answer for these two leases.
#[verifier::prophetic]
pub open spec fn one_comparison<L, F: FnOnce(&L, &L) -> bool>(same: F, left: &L, right: &L) -> bool {
    !(same.ensures((left, right), true) && same.ensures((left, right), false))
}

#[verifier::prophetic]
pub open spec fn original_lease_rule<L, F: FnOnce(&L, &L) -> bool>(
    admitted: Option<&L>, stored: &L, same: F, restored: bool,
) -> bool {
    match admitted {
        Some(lease) => same.ensures((lease, stored), restored),
        None => !restored,
    }
}

pub open spec fn admission_event_rule(
    event_sandbox: &str, change: Option<(SandboxStatus, SandboxStatus)>, sandbox: &str, predecessor: SandboxStatus,
    proved: bool,
) -> bool {
    proved == (event_sandbox@ == sandbox@ && change == Some((predecessor, SandboxStatus::Retiring)))
}

}
