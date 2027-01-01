verus! {

proof fn reveal_answer_codes()
    ensures
        "consent_required"@ != "account_inactive"@, "consent_required"@ != "proof_used"@,
        "account_inactive"@ != "proof_used"@, "person_required"@ != "exchange_not_allowed"@,
{
    reveal_strlit("consent_required"); reveal_strlit("account_inactive"); reveal_strlit("proof_used");
    reveal_strlit("person_required"); reveal_strlit("exchange_not_allowed");
    assert("consent_required"@.len() == 16 && "account_inactive"@.len() == 16);
    assert("consent_required"@[0] == 'c' && "account_inactive"@[0] == 'a');
    assert("proof_used"@.len() == 10 && "person_required"@.len() == 15 && "exchange_not_allowed"@.len() == 20);
}

pub open spec fn renewal_rule(sign_in: bool, handle: bool, result: Renewal) -> bool {
    &&& result is SignIn <==> sign_in
    &&& result is Handle <==> !sign_in && handle
    &&& result is Absent <==> !sign_in && !handle
}

// A working sign-in or handle is used as it is. The provider alone decides
// who may bring a new one. A sign-in is never widened.
pub open spec fn access_step_rule(
    renewal: Renewal, usable: bool, may_widen: bool, standing: AccountState, result: AccessStep,
) -> bool {
    let working = usable || !(renewal is Absent);
    let widen = may_widen && !(renewal is SignIn);
    &&& result is Refuse <==> standing is Closed
    &&& result is Retry <==> standing is Unread
    &&& result is Fetch <==> standing is Open && !working
    &&& result is Widen <==> standing is Open && working && widen
    &&& result is Use <==> standing is Open && working && !widen
}

// A named answer holds for a short time. Nothing else is remembered.
pub open spec fn may_ask_rule(last: Option<(FetchAnswer, u64)>, result: bool) -> bool {
    result <==> match last {
        Some((FetchAnswer::NotOffered, age)) => age >= 300,
        Some((FetchAnswer::ConsentNeeded, age)) => age >= 5,
        _ => true,
    }
}

pub open spec fn fetch_answer_rule(
    status: u16, code: Option<&str>, handle: bool, result: FetchAnswer,
) -> bool {
    let named = |of: u16, name: &str| status == of && code.is_some() && code.unwrap()@ =~= name@;
    &&& result is Fetched <==> status == 201 && handle
    &&& result is ConsentNeeded <==> named(409, "consent_required")
    &&& result is PersonNeeded <==> named(403, "person_required")
    &&& result is AccountClosed <==> named(409, "account_inactive")
    &&& result is ProofRefused <==> named(409, "proof_used") || named(400, "invalid_proof")
    &&& result is NotOffered <==> named(403, "exchange_not_allowed") || status == 404 || status == 405
    &&& result is Unclear <==> !(result is Fetched) && !(result is ConsentNeeded)
        && !(result is PersonNeeded) && !(result is AccountClosed)
        && !(result is ProofRefused) && !(result is NotOffered)
}

// Only the exact answer that names an ended handle drops it. It says nothing
// about the consent, the account or the keys of this person.
pub open spec fn handle_answer_rule(
    status: u16, code: Option<&str>, token: bool, result: HandleAnswer,
) -> bool {
    &&& result is Token <==> status == 200 && token
    &&& result is Ended <==> status == 400 && code.is_some() && code.unwrap()@ =~= "invalid_grant"@
    &&& result is Unclear <==> !(result is Token) && !(result is Ended)
}

// A fetched handle never takes the place of a sign-in or a full handle that
// arrived in the meantime. What is not kept goes back to the provider.
pub open spec fn fetched_handle_rule(
    stored: StoredAccess, limited: bool, result: FetchedHandle,
) -> bool {
    &&& result is Insert <==> stored is Absent
    &&& result is Replace <==> stored is UsedUp
    &&& result is Widen <==> stored is Limited && !limited
    &&& result is GiveBack <==> stored is Working || stored is Limited && limited
}

}
