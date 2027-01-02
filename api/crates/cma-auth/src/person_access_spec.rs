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

// A working access, somebody else's call, a job of an absent person and a key
// that this service made go on with the checks that the call already has. The provider alone decides
// which agents may bring a new access. Only the person's own read asks.
pub open spec fn access_step_rule(
    stored: StoredAccess, caller: Caller, operation: Operation, same_person: bool,
    standing: AccountState, result: AccessStep,
) -> bool {
    let asks = !(stored is Working) && !(caller is OwnKey) && !(caller is Away) && same_person;
    let work = asks && (operation is Create || operation is Message);
    let read = asks && operation is WaitingRead && caller is Person;
    &&& result is Fetch <==> (work || read) && standing is Open
    &&& result is Refuse <==> (work || read) && standing is Closed
    &&& result is Retry <==> work && standing is Unread
    &&& result is Continue <==> !(result is Fetch) && !(result is Refuse) && !(result is Retry)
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

// Work stops only for a refusal by name or an unclear answer. A read stops
// only for a closed account.
pub open spec fn after_fetch_rule(
    operation: Operation, answer: FetchAnswer, result: AfterFetch,
) -> bool {
    let work = operation is Create || operation is Message;
    &&& result is Publish <==> answer is Fetched
    &&& result is AskConsent <==> work && answer is ConsentNeeded
    &&& result is NeedPerson <==> work && answer is PersonNeeded
    &&& result is Refuse <==> answer is AccountClosed
    &&& result is Retry <==> work && (answer is ProofRefused || answer is Unclear)
    &&& result is Continue <==> !(answer is Fetched) && !(answer is AccountClosed)
        && (!work || answer is NotOffered || answer is NotKnown)
}

// Only an answer that holds for everybody is kept for a short time. A person
// who was asked to agree can press at any moment, so that is never remembered.
pub open spec fn may_ask_rule(last: Option<(FetchAnswer, u64)>, result: bool) -> bool {
    result <==> match last {
        Some((FetchAnswer::NotOffered, age)) => age >= 300,
        Some((FetchAnswer::NotKnown, age)) => age >= 30,
        _ => true,
    }
}

// Only the exact answer that names an ended handle drops it. It says nothing
// about the consent, the account or the keys of this person.
pub open spec fn handle_answer_rule(
    status: u16, code: Option<&str>, token: bool, result: HandleAnswer,
) -> bool {
    &&& result is Token <==> status == 200 && code.is_none() && token
    &&& result is Ended <==> status == 400 && !token && code.is_some()
        && code.unwrap()@ =~= "invalid_grant"@
    &&& result is Unclear <==> !(result is Token) && !(result is Ended)
}

// A fetched handle never takes the place of an access that arrived in the
// meantime. What is not kept goes back to the provider.
pub open spec fn fetched_handle_rule(stored: StoredAccess, result: FetchedHandle) -> bool {
    &&& result is Insert <==> stored is Absent
    &&& result is Replace <==> stored is UsedUp
    &&& result is GiveBack <==> stored is Working
}

// A change needs one exact state of the row. Once the store refused it or that
// row is gone or has moved on, it can never happen, and only then the handle
// goes back. An incarnation is never used twice, and a revision only grows.
// A first insert needs no row. Another row that is stored now can be removed
// again, so what is read never rules the insert out.
pub open spec fn may_still_happen(needed: RowState, read: RowState) -> bool {
    match (needed, read) {
        (RowState::Absent, _) => true,
        (
            RowState::Row { incarnation, revision },
            RowState::Row { incarnation: now, revision: at },
        ) => revision == at && incarnation@ =~= now@,
        _ => false,
    }
}

pub open spec fn unconfirmed_write_rule(
    offered: &str, needed: Option<RowState>, read: Option<RowState>, stored: Option<&str>,
    result: UnconfirmedWrite,
) -> bool {
    let ours = stored.is_some() && stored.unwrap()@ =~= offered@;
    let possible = needed.is_some() && read.is_some() && may_still_happen(needed.unwrap(), read.unwrap());
    &&& result is Stored <==> read.is_some() && ours
    &&& result is GiveBack <==> read.is_some() && !ours && !possible
    &&& result is Leave <==> !(result is Stored) && !(result is GiveBack)
}

// Only an ended sign-in leaves something that can still renew the access.
pub open spec fn ended_source_rule(ended: Renewal, handle: bool, result: EndedSource) -> bool {
    &&& result is UseHandle <==> ended is SignIn && handle
    &&& result is Clear <==> !(result is UseHandle)
}

// A call goes on only with a service that the stored consent names. A list
// that cannot be read allows nothing and accuses nobody. Once there is an
// access the general question never comes back, the missing service is named.
pub open spec fn service_answer_rule(
    access: bool, allowed: Option<bool>, result: ServiceAnswer,
) -> bool {
    &&& result is AskAccess <==> !access
    &&& result is Continue <==> access && allowed == Some(true)
    &&& result is NameService <==> access && allowed == Some(false)
    &&& result is Retry <==> access && allowed is None
}

pub open spec fn may_publish_rule(before: &str, now: Option<&str>, erasing: bool, result: bool) -> bool {
    result <==> !erasing && now.is_some() && before@ =~= now.unwrap()@
}

pub open spec fn app_may_end_key_rule(
    approval_needed: bool, key_named: bool, same_issuer: bool, parent_covers: bool,
    claim_held: bool, access: Option<StoredAccess>, result: bool,
) -> bool {
    result <==> approval_needed && key_named && same_issuer && parent_covers && claim_held
        && (access == Some(StoredAccess::Absent) || access == Some(StoredAccess::UsedUp))
}

pub open spec fn complete_row_rule(handle: bool, token: bool, result: bool) -> bool {
    result <==> (handle ==> token)
}

pub open spec fn renew_again_rule(renewal: Renewal, due: bool, result: bool) -> bool {
    result <==> renewal is Handle && due
}

pub open spec fn complete_access_rule(
    error: bool, refresh: bool, bearer: bool, lifetime: u64, token: bool,
    count: usize, scopes: [bool; 5], services: bool, result: bool,
) -> bool {
    result <==> !error && !refresh && bearer && 1 <= lifetime <= 300 && token
        && count == 5 && (forall |i: int| 0 <= i < 5 ==> scopes@[i]) && services
}

pub open spec fn token_evidence_rule(
    status: u16, access: Option<bool>, bearer: Option<bool>, issued: Option<bool>,
    lifetime: Option<u64>, refresh: bool, result: bool,
) -> bool {
    let ordinary = access == Some(true) && bearer == Some(true) && issued != Some(false)
        && lifetime.is_some() && 1 <= lifetime.unwrap() <= 300 && !refresh;
    let empty = access.is_none() && bearer.is_none() && issued.is_none() && lifetime.is_none() && !refresh;
    result <==> (status == 200 && ordinary) || (status == 400 && !empty)
}

pub open spec fn same_access_rule(
    owner: &str, subject: &str, initial: &str, current: &str,
    before: AccessIdentity, now: AccessIdentity, result: bool,
) -> bool {
    result <==> owner@ =~= subject@ && initial@ =~= current@ && match (before, now) {
        (AccessIdentity::Binding { id, key }, AccessIdentity::Binding { id: other, key: signer }) =>
            id@ =~= other@ && key@ =~= signer@,
        (AccessIdentity::Token { generation, access }, AccessIdentity::Token { generation: at, access: token }) =>
            generation == at && access@ =~= token@,
        _ => false,
    }
}

pub open spec fn after_return_rule(absent: bool, attempted: bool, damaged: bool, result: ErasureReturn) -> bool {
    &&& result is Continue <==> absent || attempted
    &&& result is Warn <==> !absent && !attempted && damaged
    &&& result is Retry <==> !absent && !attempted && !damaged
}

}
