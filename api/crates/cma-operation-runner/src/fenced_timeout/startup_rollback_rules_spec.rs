verus! {

pub open spec fn startup_hex_digit(value: u8) -> bool {
    48 <= value <= 57 || 65 <= value <= 70 || 97 <= value <= 102
}

pub open spec fn startup_checkout_refusal_result(expected: Option<&str>, effect: &str, request_digest: &[u8], detail: &str, result: bool) -> bool {
    let receipt_names_the_operation = expected matches Some(key) && key@ == effect@;
    let well_formed = request_digest@.len() == 64 && (forall |i: int| 0 <= i < 64 ==> startup_hex_digit(#[trigger] request_digest@[i]));
    result == (receipt_names_the_operation && well_formed && detail@.len() > 0)
}

pub open spec fn startup_checkout_lease_result(start_agent: bool, fencing_rollback: bool, allowed: bool) -> bool {
    allowed <==> start_agent && fencing_rollback
}

pub open spec fn startup_worktree_rollback_result(
    kind: MajorOpKind, phase: OpExecPhase, expected_effect: &str, effect_key: &str,
    request_digest: &[u8], detail: &str, accepted: bool,
) -> bool {
    let admits_worktree_refusal = kind is StartAgent && phase is FencingRollback;
    let digest_is_well_formed = request_digest@.len() == 64
        && (forall |i: int| 0 <= i < 64 ==> startup_hex_digit(#[trigger] request_digest@[i]));
    accepted <==> admits_worktree_refusal && expected_effect@ == effect_key@
        && digest_is_well_formed && detail@.len() != 0
}

}
