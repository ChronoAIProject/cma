verus! {

pub open spec fn recovery_save_disposition_rule(
    status: SandboxStatus, has_recovery: bool, result: RecoverySaveDisposition,
) -> bool {
    (result is Retiring) <==> (!has_recovery && (status is Retiring || status is Retired))
}

pub open spec fn recovery_attempt_equality_rule(current: bool, next: bool, equal: bool) -> bool {
    equal <==> (current == next)
}

} // verus!
