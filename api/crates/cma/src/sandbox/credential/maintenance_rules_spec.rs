verus! {
pub open spec fn issuer_http_refusal_rule(
    status: u16, maintenance_revoke: bool, refusal: IssuerRefusal,
) -> bool {
    let approval = maintenance_revoke && (status == 401 || status == 403);
    let retryable = status == 429 || 500 <= status;
    &&& (refusal is ApprovalRequired <==> approval)
    &&& (refusal is Unavailable <==> retryable)
    &&& (refusal is Security <==> !approval && !retryable)
}

pub open spec fn maintenance_preparation_result_rule<T, E>(
    outcome: PreparationOutcome<T, E>, authority_unavailable: E, result: Result<T, E>,
) -> bool {
    &&& (forall |completed| outcome == PreparationOutcome::Completed(completed) ==> result == completed)
    &&& ((outcome is Elapsed || outcome is DependencyUnavailable) ==> result == Err(authority_unavailable))
}
}
