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

// Something that renews the access, or a short token that is still valid.
pub open spec fn stored_access_rule(
    row: bool, renewal: Renewal, usable: bool, result: StoredAccess,
) -> bool {
    &&& result is Absent <==> !row
    &&& result is Working <==> row && (usable || !(renewal is Absent))
    &&& result is UsedUp <==> row && !usable && renewal is Absent
}

// A working access goes on with the checks that the call already has. The
// provider alone decides which agents may bring a new one. A key that this
// service made never asks. Only the person's own read asks.
pub open spec fn access_step_rule(
    stored: StoredAccess, caller: Caller, operation: Operation, same_person: bool,
    standing: AccountState, result: AccessStep,
) -> bool {
    let without = !(stored is Working) && !(caller is OwnKey);
    let work = without && (operation is Create || operation is Message);
    let read = without && operation is WaitingRead && caller is Person;
    &&& result is Fetch <==> (work || read) && same_person && standing is Open
    &&& result is Refuse <==> work && same_person && standing is Closed
    &&& result is Retry <==> work && (!same_person || standing is Unread)
    &&& result is Use <==> !(result is Fetch) && !(result is Refuse) && !(result is Retry)
}

pub open spec fn fetch_answer_rule(
    status: u16, code: Option<&str>, complete: bool, limited: Option<bool>, result: FetchAnswer,
) -> bool {
    let named = |of: u16, name: &str| status == of && code.is_some() && code.unwrap()@ =~= name@;
    &&& result is Fetched <==> status == 201 && code.is_none() && complete && limited == Some(false)
    &&& result is ConsentNeeded <==> named(409, "consent_required")
    &&& result is PersonNeeded <==> named(403, "person_required")
    &&& result is AccountClosed <==> named(409, "account_inactive")
    &&& result is ProofRefused <==> named(409, "proof_used") || named(400, "invalid_proof")
    &&& result is NotOffered <==> named(403, "exchange_not_allowed")
    &&& result is NotKnown <==> status == 404 || status == 405
    &&& result is Unclear <==> !(result is Fetched) && !(result is ConsentNeeded)
        && !(result is PersonNeeded) && !(result is AccountClosed)
        && !(result is ProofRefused) && !(result is NotOffered) && !(result is NotKnown)
}

// Work stops only for a refusal by name or an unclear answer. A read never stops.
pub open spec fn after_fetch_rule(
    operation: Operation, answer: FetchAnswer, result: AfterFetch,
) -> bool {
    let work = operation is Create || operation is Message;
    &&& result is Publish <==> answer is Fetched
    &&& result is AskConsent <==> work && answer is ConsentNeeded
    &&& result is NeedPerson <==> work && answer is PersonNeeded
    &&& result is Refuse <==> work && answer is AccountClosed
    &&& result is Retry <==> work && (answer is ProofRefused || answer is Unclear)
    &&& result is Continue <==> !(answer is Fetched)
        && (!work || answer is NotOffered || answer is NotKnown)
}

// A named answer holds for a short time. Nothing else is remembered.
pub open spec fn may_ask_rule(last: Option<(FetchAnswer, u64)>, result: bool) -> bool {
    result <==> match last {
        Some((FetchAnswer::NotOffered, age)) => age >= 300,
        Some((FetchAnswer::NotKnown, age)) => age >= 30,
        Some((FetchAnswer::ConsentNeeded, age)) => age >= 5,
        _ => true,
    }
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

// A fetched handle never takes the place of an access that arrived in the
// meantime. What is not kept goes back to the provider.
pub open spec fn fetched_handle_rule(stored: StoredAccess, result: FetchedHandle) -> bool {
    &&& result is Insert <==> stored is Absent
    &&& result is Replace <==> stored is UsedUp
    &&& result is GiveBack <==> stored is Working
}

}
