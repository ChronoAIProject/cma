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


#[verifier::prophetic]
pub open spec fn home_payload_matches<'a, P, T, F: Fn(&'a P, &'a T) -> bool>(
    payloads: &'a [P], target: &'a T, covers: F, index: int,
) -> bool {
    covers.ensures((&payloads@[index], target), true)
}

#[verifier::prophetic]
pub open spec fn home_history_answers<'a, P, T, F: Fn(&'a P, &'a T) -> bool>(
    payloads: &'a [P], target: &'a T, covers: F,
) -> bool {
    forall |i: int| 0 <= i < payloads@.len()
        && (forall |past: int| 0 <= past < i ==> !(#[trigger] home_payload_matches(payloads, target, covers, past)))
        ==> #[trigger] crate::rules::answers_one_result_for(covers, &payloads@[i], target)
}

#[verifier::prophetic]
pub open spec fn home_history_coverage_rule<'a, P, T, F: Fn(&'a P, &'a T) -> bool>(
    payloads: &'a [P], target: &'a T, covers: F, covered: bool,
) -> bool {
    covered == (exists |i: int| 0 <= i < payloads@.len()
        && #[trigger] home_payload_matches(payloads, target, covers, i))
}

#[verifier::prophetic]
pub open spec fn home_release_answers<'a, P, T, C: Fn(&'a P, &'a T) -> bool, E: Fn(&'a T, &'a T) -> bool>(
    prior_home: bool, history: &'a [P], target: &'a T, unpaid: &'a [T], covers: C, same_target: E,
) -> bool {
    &&& (!prior_home ==> home_history_answers(history, target, covers))
    &&& (!prior_home && home_history_coverage_rule(history, target, covers, false)
        ==> home_history_answers(unpaid, target, same_target))
}

#[verifier::prophetic]
pub open spec fn home_release_pending_rule<'a, P, T, C: Fn(&'a P, &'a T) -> bool, E: Fn(&'a T, &'a T) -> bool>(
    prior_home: bool, history: &'a [P], target: &'a T, unpaid: &'a [T], covers: C, same_target: E, pending: bool,
) -> bool {
    pending == (!prior_home
        && home_history_coverage_rule(history, target, covers, false)
        && home_history_coverage_rule(unpaid, target, same_target, false))
}

pub open spec fn retirement_debt_reference_valid(
    reference: RetirementDebtReference<'_>, kind: CompensationDebtKind,
    admitted_key: &str, admitted_fence: u64,
) -> bool {
    reference.kind == kind && (reference.key@ == admitted_key@ ==> reference.origin_fence == admitted_fence)
}

pub open spec fn retirement_debt_expectation_rule(expectation: RetirementDebtExpectation<'_>) -> bool {
    match expectation {
        RetirementDebtExpectation::NoEffect { observed, expected } => observed@ == expected@,
        RetirementDebtExpectation::Debts { references, kind, admitted_key, admitted_fence } => {
            &&& references@.len() > 0
            &&& forall |i: int| 0 <= i < references@.len()
                ==> retirement_debt_reference_valid(#[trigger] references@[i], kind, admitted_key, admitted_fence)
            &&& forall |i: int, j: int| #![trigger references@[i], references@[j]]
                0 <= i < j < references@.len() ==> references@[i].key@ != references@[j].key@
        },
    }
}


#[verifier::prophetic]
pub open spec fn retirement_debt_groups_answers<'a, G, F: Fn(&'a G, CompensationDebtKind) -> bool>(
    credential: &'a G, channel: &'a G, home: &'a G, validate: F,
) -> bool {
    &&& crate::rules::answers_one_result_for(validate, credential, CompensationDebtKind::CredentialRevoke)
    &&& (validate.ensures((credential, CompensationDebtKind::CredentialRevoke), true)
        ==> crate::rules::answers_one_result_for(validate, channel, CompensationDebtKind::ChannelUnbind))
    &&& (validate.ensures((credential, CompensationDebtKind::CredentialRevoke), true)
        && validate.ensures((channel, CompensationDebtKind::ChannelUnbind), true)
        ==> crate::rules::answers_one_result_for(validate, home, CompensationDebtKind::HomeStorageRelease))
}

#[verifier::prophetic]
pub open spec fn retirement_debt_groups_rule<'a, G, F: Fn(&'a G, CompensationDebtKind) -> bool>(
    credential: &'a G, channel: &'a G, home: &'a G, validate: F,
) -> bool {
    &&& validate.ensures((credential, CompensationDebtKind::CredentialRevoke), true)
    &&& validate.ensures((channel, CompensationDebtKind::ChannelUnbind), true)
    &&& validate.ensures((home, CompensationDebtKind::HomeStorageRelease), true)
}

#[verifier::prophetic]
pub open spec fn dispatched_home_history_answers<'a, P, T, F: Fn(&'a P, &'a T) -> bool>(
    status: Option<&str>, history: &'a [P], target: &'a T, covers: F,
) -> bool {
    (status matches Some(observed) && observed@ == "failed"@)
        ==> home_history_answers(history, target, covers)
}

#[verifier::prophetic]
pub open spec fn dispatched_home_history_rule<'a, P, T, F: Fn(&'a P, &'a T) -> bool>(
    status: Option<&str>, history: &'a [P], target: &'a T, covers: F, allowed: bool,
) -> bool {
    allowed == match status {
        Some(observed) => observed@ == "provisioning"@
            || (observed@ == "failed"@ && home_history_coverage_rule(history, target, covers, true)),
        None => false,
    }
}

}
