verus! {
// Only the post-trim lengths matter. Padding a nonblank field is allowed.
pub open spec fn evidence_result(issuer: usize, subject: usize, credential: usize,
                                 result: Result<(), MembershipError>) -> bool {
    if issuer > 0 && subject > 0 && credential > 0 { result == Ok(()) }
    else { result == Err(MembershipError::InvalidEvidence) }
}
}

verus! {
pub open spec fn credential_validation(context: &CredentialContext, result: Result<(), MembershipError>) -> bool {
    result == if crate::text::has_non_whitespace(context.issuer@) && crate::text::has_non_whitespace(context.subject.0@) && crate::text::has_non_whitespace(context.credential_id@) {
        Ok(())
    } else {
        Err(MembershipError::InvalidEvidence)
    }
}

pub open spec fn delegated_input_text(grant_id: &str, result: &String) -> bool {
    result@ == "cma-delegated-custody\0"@ + grant_id@
}
}
