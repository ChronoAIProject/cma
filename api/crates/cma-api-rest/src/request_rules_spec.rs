verus! {

pub open spec fn page_limit_rule(requested: Option<u32>, default: u32, result: u32) -> bool {
    (requested.is_none() ==> result == default)
        && (requested.is_some() ==> result == requested.unwrap())
}

pub open spec fn revalidation_rule(malformed: bool, matched: bool, result: bool) -> bool {
    (result <==> matched && !malformed)
}

pub open spec fn covered_key_rule(
    covered: bool,
    post: bool,
    collection: bool,
    query_present: bool,
    backend_present: bool,
    result: bool,
) -> bool {
    (!result <==> covered && (!backend_present || query_present || !collection || !post))
}

pub open spec fn operator_key_rule(bytes: Seq<u8>, result: bool) -> bool {
    (result <==> 1 <= bytes.len() <= 128
        && forall|index: int| 0 <= index < bytes.len() ==> 33 <= #[trigger] bytes[index] <= 126)
}

}

verus! {

pub open spec fn key_problem_rule(
    problem: IdempotencyProblem,
    result: (u16, &'static str, &'static str, &'static str),
) -> bool {
    let (status, slug, code, detail) = result;
    &&& ((status == 400) <==> (problem is Missing || problem is Invalid))
    &&& ((status == 409) <==> (problem is Pending || problem is RecoveryRequired))
    &&& ((status == 422) <==> (problem is Reused))
    &&& (problem is Missing ==> slug == "missing-idempotency-key"
        && code == "missing_idempotency_key"
        && detail == "This operation requires an Idempotency-Key header.")
    &&& (problem is Invalid ==> slug == "invalid-idempotency-key"
        && code == "invalid_idempotency_key"
        && detail == "Idempotency-Key must contain between 1 and 255 visible ASCII bytes.")
    &&& (problem is Pending ==> slug == "idempotency-in-flight"
        && code == "idempotency_in_flight"
        && detail == "An operation with this Idempotency-Key is still in progress. Retry shortly.")
    &&& (problem is RecoveryRequired ==> slug == "idempotency-recovery-required"
        && code == "idempotency_recovery_required"
        && detail == "The previous execution ended without a replay receipt. This Idempotency-Key remains fenced unless the original execution records its exact result; manual review of durable state is required.")
    &&& (problem is Reused ==> slug == "idempotency-key-reused"
        && code == "idempotency_key_reused"
        && detail == "This Idempotency-Key already names a different request.")
}

}
