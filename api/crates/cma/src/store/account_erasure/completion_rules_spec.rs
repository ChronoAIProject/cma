verus! {

pub open spec fn account_completion_proof_kind_rule(
    present: bool, stored: Option<&str>, expected: &str, kind: CompletionProof,
) -> bool {
    let matches_value = stored matches Some(value) && value@ == expected@;
    &&& (kind is Legacy) == !present
    &&& (kind is Exact) == (present && matches_value)
    &&& (kind is Invalid) == (present && !matches_value)
}

pub open spec fn account_completion_publication_rule(
    kind: CompletionProof, receipt: CompletionReceipt, plan: CompletionPublication,
) -> bool {
    let can_emit = kind is Exact && (receipt is Exact || receipt is Missing);
    let must_save_proof = kind is Legacy && receipt is Exact;
    &&& (plan is Emit) == can_emit
    &&& (plan is SaveProof) == must_save_proof
    &&& (plan is Hold) == (!can_emit && !must_save_proof)
}

pub open spec fn account_completion_receipt_rule(
    observed: Option<ReceiptObservation<'_>>, committed_at: &str, receipt: CompletionReceipt,
) -> bool {
    let completed = observed matches Some(row)
        && (row.stored_status matches Some(status) && status@ == "completed"@)
        && (row.decoded matches Some(decoded) && decoded.completed);
    let time_matches = observed matches Some(row) && row.decoded matches Some(decoded)
        && decoded.completed_at matches Some(at) && at@ == committed_at@;
    &&& (receipt is Missing) == observed.is_none()
    &&& ((receipt is Exact) ==> (completed && time_matches))
    &&& ((completed && time_matches) ==> (receipt is Exact))
}

}
