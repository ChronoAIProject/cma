verus! {

pub open spec fn recovery_receipt_source_rule(
    incarnation: &str,
    publication_key: &str,
    expected_incarnation: &str,
    expected_key: &str,
    result: bool,
) -> bool {
    result == ((incarnation@, publication_key@) == (expected_incarnation@, expected_key@))
}

pub open spec fn recovery_receipt_lineage_rule(
    admitted: RecoveryPublication,
    latest: RecoveryPublication,
    failure_seq: u64,
    retained: ResultPosition,
    current: ResultPosition,
    result: bool,
) -> bool {
    let failure = failure_seq as int;
    let exact_admission = (admitted.expected_seq as int, admitted.last_seq as int) == (failure, failure)
        && admitted.result_revision as int == admitted.expected_revision as int + 1;
    let later_receipt = latest.result_revision >= admitted.result_revision
        && latest.last_seq >= admitted.last_seq;
    let visible = current.revision >= retained.revision && current.sequence >= retained.sequence;
    result == (exact_admission && later_receipt && visible)
}

pub open spec fn recovery_receipt_bound_rule(binding: &RecoveryBinding<'_>, result: bool) -> bool {
    result <==> {
        &&& crate::agent_capacity_recovery::result_rules::recovery_identity_result(binding.agent, binding.request, true)
        &&& recovery_receipt_source_rule(binding.incarnation.0, binding.key.0, binding.incarnation.1, binding.key.1, true)
        &&& recovery_receipt_lineage_rule(binding.admitted, binding.latest, binding.failure_seq, binding.retained, binding.current, true)
    }
}

#[verifier::prophetic]
pub open spec fn recovery_digest_kept_rule<E, F: FnOnce() -> Result<bool, E>>(retained: bool, digest: F, result: Result<bool, E>) -> bool {
    if retained {
        digest.ensures((), result)
    } else {
        result matches Ok(kept) && kept
    }
}

// The digest is read with one result.
#[verifier::prophetic]
pub open spec fn single_digest_answer<E, F: FnOnce() -> Result<bool, E>>(digest: F) -> bool {
    forall |a: Result<bool, E>, b: Result<bool, E>| #[trigger] digest.ensures((), a) && #[trigger] digest.ensures((), b) ==> a == b
}

}
