verus! {
// Only the post-trim lengths matter. Padding a nonblank field is allowed.
pub open spec fn evidence_result(issuer: usize, subject: usize, credential: usize,
                                 result: Result<(), MembershipError>) -> bool {
    if issuer > 0 && subject > 0 && credential > 0 { result == Ok(()) }
    else { result == Err(MembershipError::InvalidEvidence) }
}
}
