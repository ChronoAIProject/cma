verus! {

pub open spec fn settled_credential_rule<R, A, D>(
    original: CredentialCustody<R, A, D>, settled: CredentialCustody<R, A, D>,
) -> bool {
    &&& settled.retained == original.retained
    &&& !settled.delivered
    &&& settled.current is None
    &&& settled.pending is None
    &&& settled.revoke_debt@.len() == 0
}

/// The two credentials are compared first. Only a changed one is settled, once, and then compared with that
/// settled form. Each step has one answer.
#[verifier::prophetic]
pub open spec fn credential_answers<C, S: FnOnce(&C) -> C, F: Fn(&C, &C) -> bool>(
    current: &C, next: &C, settle: S, equal: F,
) -> bool {
    &&& crate::rules::answers_one_result_for(equal, current, next)
    &&& (equal.ensures((current, next), false) ==> {
        &&& crate::rules::answers_one_result_to(settle, current)
        &&& forall |settled: C| #[trigger] settle.ensures((current,), settled)
            ==> crate::rules::answers_one_result_for(equal, next, &settled)
    })
}

#[verifier::prophetic]
pub open spec fn credential_custody_rule<C, S: FnOnce(&C) -> C, F: Fn(&C, &C) -> bool>(
    current: &C, next: &C, settle: S, equal: F, preserved: bool,
) -> bool {
    ||| preserved && equal.ensures((current, next), true)
    ||| equal.ensures((current, next), false) && exists |settled: C|
        #[trigger] settle.ensures((current,), settled) && equal.ensures((next, &settled), preserved)
}

/// Without an action nothing is asked. Otherwise each question is asked only after the one before it has held, and
/// has one answer.
#[verifier::prophetic]
pub open spec fn parent_answers<A, P, M, L, C>(
    action: Option<&A>, current: &P, next: &P, matches: M, same_lifecycle: L, keeps_credential: C,
) -> bool
where M: Fn(&A, &P) -> bool, L: Fn(&P, &P) -> bool, C: Fn(&P, &P) -> bool
{
    match action {
        None => true,
        Some(action) => {
            &&& crate::rules::answers_one_result_for(matches, action, current)
            &&& (matches.ensures((action, current), true) ==> crate::rules::answers_one_result_for(matches, action, next))
            &&& (matches.ensures((action, current), true) && matches.ensures((action, next), true)
                ==> crate::rules::answers_one_result_for(same_lifecycle, current, next))
            &&& (matches.ensures((action, current), true) && matches.ensures((action, next), true)
                && same_lifecycle.ensures((current, next), true)
                ==> crate::rules::answers_one_result_for(keeps_credential, current, next))
        },
    }
}

#[verifier::prophetic]
pub open spec fn parent_custody_rule<A, P, M, L, C>(
    action: Option<&A>, current: &P, next: &P, matches: M, same_lifecycle: L, keeps_credential: C,
    result: Result<(), ChangedCustody>,
) -> bool
where M: Fn(&A, &P) -> bool, L: Fn(&P, &P) -> bool, C: Fn(&P, &P) -> bool
{
    match (action, result) {
        (None, saved) => saved is Ok,
        (Some(action), Ok(())) => {
            &&& matches.ensures((action, current), true)
            &&& matches.ensures((action, next), true)
            &&& same_lifecycle.ensures((current, next), true)
            &&& keeps_credential.ensures((current, next), true)
        },
        (Some(action), Err(_)) => {
            ||| matches.ensures((action, current), false)
            ||| matches.ensures((action, next), false)
            ||| same_lifecycle.ensures((current, next), false)
            ||| keeps_credential.ensures((current, next), false)
        },
    }
}

}
