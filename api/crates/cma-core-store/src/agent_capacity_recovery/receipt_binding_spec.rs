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

}
