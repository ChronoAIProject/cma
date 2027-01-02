//! Decisions about the access a person brings from the identity provider.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("person_access_spec.rs");

/// What renews the short access token of a person.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Renewal {
    SignIn,
    Handle,
    Absent,
}

// Rule — A stored sign-in answers before a handle.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_rule(sign_in, handle, result)))]
pub fn renewal(sign_in: bool, handle: bool) -> Renewal {
    if sign_in {
        Renewal::SignIn
    } else if handle {
        Renewal::Handle
    } else {
        Renewal::Absent
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoredAccess {
    Absent,
    UsedUp,
    Working,
}

// Rule — A stored access works while something renews it or its short token is still valid.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_access_rule(row, renewal, usable, result)))]
pub fn stored_access(row: bool, renewal: Renewal, usable: bool) -> StoredAccess {
    if !row {
        StoredAccess::Absent
    } else if usable || !matches!(renewal, Renewal::Absent) {
        StoredAccess::Working
    } else {
        StoredAccess::UsedUp
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountState {
    Open,
    Closed,
    Unread,
}

/// Who makes the call, from verified evidence only.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caller {
    /// The signed-in person, with the provider's reference to their own session.
    Person,
    /// The person's identity without that reference: a job or another app acts
    /// for them. The provider would refuse, so it is never asked.
    Away,
    /// An agent or a key. The provider says whether the person started it.
    Agent,
    /// A key that this service made for its own agents.
    OwnKey,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Create,
    Message,
    /// Read one creation of this person that waits for an access.
    WaitingRead,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessStep {
    /// Go on with the checks that this call already has. Nothing is granted here.
    Continue,
    Fetch,
    Refuse,
    Retry,
}

// Rule — Ask for an access only when none works, for the person of this call and on an open account. A call for somebody else, a job of an absent person and a key that this service made go on with the checks they already have.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures access_step_rule(stored, caller, operation, same_person, standing, result)
))]
pub fn access_step(
    stored: StoredAccess,
    caller: Caller,
    operation: Operation,
    same_person: bool,
    standing: AccountState,
) -> AccessStep {
    if matches!(stored, StoredAccess::Working)
        || matches!(caller, Caller::OwnKey | Caller::Away)
        || !same_person
    {
        return AccessStep::Continue;
    }
    match (operation, standing) {
        (Operation::WaitingRead, _) if !matches!(caller, Caller::Person) => AccessStep::Continue,
        (_, AccountState::Open) => AccessStep::Fetch,
        (_, AccountState::Closed) => AccessStep::Refuse,
        (Operation::WaitingRead, _) => AccessStep::Continue,
        (_, AccountState::Unread) => AccessStep::Retry,
    }
}

/// What one answer to the request for a handle says.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchAnswer {
    Fetched,
    /// The person has to agree at the provider.
    ConsentNeeded,
    /// This caller cannot bring an access. The person can.
    PersonNeeded,
    AccountClosed,
    /// This proof was used or has ended. It says nothing about the person.
    ProofRefused,
    /// The provider does not do this for this app.
    NotOffered,
    /// The provider does not know this request. It says nothing about the app.
    NotKnown,
    Unclear,
}

// Rule — Only the exact named answers decide. An access counts only when its reply is complete and says that it has no narrower limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures fetch_answer_rule(status, code, complete, limited, result)
))]
pub fn fetch_answer(
    status: u16,
    code: Option<&str>,
    complete: bool,
    limited: Option<bool>,
) -> FetchAnswer {
    #[cfg(verus_keep_ghost)]
    proof! { reveal_answer_codes(); }
    match (status, code) {
        (201, None) if complete && matches!(limited, Some(false)) => FetchAnswer::Fetched,
        (404 | 405, _) => FetchAnswer::NotKnown,
        (400, Some(code)) if code == "invalid_proof" => FetchAnswer::ProofRefused,
        (403, Some(code)) if code == "person_required" => FetchAnswer::PersonNeeded,
        (403, Some(code)) if code == "exchange_not_allowed" => FetchAnswer::NotOffered,
        (409, Some(code)) if code == "consent_required" => FetchAnswer::ConsentNeeded,
        (409, Some(code)) if code == "account_inactive" => FetchAnswer::AccountClosed,
        (409, Some(code)) if code == "proof_used" => FetchAnswer::ProofRefused,
        _ => FetchAnswer::Unclear,
    }
}

/// What the call does after it asked for an access.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterFetch {
    Publish,
    /// Go on as if nothing had been asked.
    Continue,
    AskConsent,
    NeedPerson,
    Refuse,
    Retry,
}

// Rule — A refusal by name reaches the caller, an unclear answer is tried again, and a provider without this request changes nothing. A read goes on unless the account is closed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures after_fetch_rule(operation, answer, result)))]
pub fn after_fetch(operation: Operation, answer: FetchAnswer) -> AfterFetch {
    match answer {
        FetchAnswer::Fetched => AfterFetch::Publish,
        FetchAnswer::AccountClosed => AfterFetch::Refuse,
        FetchAnswer::NotOffered | FetchAnswer::NotKnown => AfterFetch::Continue,
        _ if matches!(operation, Operation::WaitingRead) => AfterFetch::Continue,
        FetchAnswer::ConsentNeeded => AfterFetch::AskConsent,
        FetchAnswer::PersonNeeded => AfterFetch::NeedPerson,
        FetchAnswer::ProofRefused | FetchAnswer::Unclear => AfterFetch::Retry,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferState {
    Unknown,
    Off,
    Offered,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const OFFER_LIFETIME_NS: u128 = 600_000_000_000;

// Rule — Only a definite offer at most 600 seconds old permits personal access on an ordinary call.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures may_ask_rule(state, age_ns, result)))]
pub fn may_ask(state: OfferState, age_ns: u128) -> bool {
    matches!(state, OfferState::Offered) && age_ns <= OFFER_LIFETIME_NS
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandleAnswer {
    Token,
    Ended,
    Unclear,
}

// Rule — A token counts only without an error, and only an exact invalid_grant without a token ends the handle. A lost, limited or contradictory answer keeps it.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures handle_answer_rule(status, code, token, result)
))]
pub fn handle_answer(status: u16, code: Option<&str>, token: bool) -> HandleAnswer {
    match code {
        None if status == 200 && token => HandleAnswer::Token,
        Some(code) if status == 400 && !token && code == "invalid_grant" => HandleAnswer::Ended,
        _ => HandleAnswer::Unclear,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchedHandle {
    Insert,
    Replace,
    GiveBack,
}

// Rule — A fetched handle fills an empty or used-up place. It never replaces a working access.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fetched_handle_rule(stored, result)))]
pub fn fetched_handle(stored: StoredAccess) -> FetchedHandle {
    match stored {
        StoredAccess::Absent => FetchedHandle::Insert,
        StoredAccess::UsedUp => FetchedHandle::Replace,
        StoredAccess::Working => FetchedHandle::GiveBack,
    }
}

/// What becomes of a fetched handle when its write did not report success.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnconfirmedWrite {
    Stored,
    GiveBack,
    /// It may still be stored. Nothing goes back, and the call is tried again.
    Leave,
}

/// The state of one stored access that a write needs, or that was read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowState<'a> {
    Absent,
    Row {
        incarnation: &'a str,
        revision: u64,
    },
}

// Rule — The offered handle that is stored stays. Any other goes back only when its write can never happen any more: the store refused it, or it needs a row that is gone or has moved on. A first insert may still arrive whatever is stored now, because that row can be removed again.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures unconfirmed_write_rule(offered, needed, read, stored, result)
))]
pub fn unconfirmed_write(
    offered: &str,
    needed: Option<RowState<'_>>,
    read: Option<RowState<'_>>,
    stored: Option<&str>,
) -> UnconfirmedWrite {
    let Some(read) = read else {
        return UnconfirmedWrite::Leave;
    };
    if let Some(stored) = stored {
        if stored == offered {
            return UnconfirmedWrite::Stored;
        }
    }
    let possible = match (needed, read) {
        (None, _) => false,
        (Some(RowState::Absent), _) => true,
        (
            Some(RowState::Row { incarnation, revision }),
            RowState::Row { incarnation: now, revision: at },
        ) => revision == at && incarnation == now,
        _ => false,
    };
    if possible {
        UnconfirmedWrite::Leave
    } else {
        UnconfirmedWrite::GiveBack
    }
}

/// What a stored access does when its provider ended the source that renewed it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndedSource {
    /// The kept handle takes over and is asked in the same call.
    UseHandle,
    Clear,
}

// Rule — A sign-in that ended hands over to the handle that was kept beside it. Without one, or when the handle itself ended, nothing renews this access any more.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ended_source_rule(ended, handle, result)))]
pub fn ended_source(ended: Renewal, handle: bool) -> EndedSource {
    if handle && matches!(ended, Renewal::SignIn) {
        EndedSource::UseHandle
    } else {
        EndedSource::Clear
    }
}

/// What a call gets that needs one service of the person.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceAnswer {
    Continue,
    /// There is no access yet. The person is asked for everything at once.
    AskAccess,
    /// The person has agreed, but not to this service. It is named.
    NameService,
    Retry,
}

// Rule — The general question comes only while there is no access. After it the person is told which service is missing, and is never asked the same again.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures service_answer_rule(access, allowed, result)))]
pub fn service_answer(access: bool, allowed: Option<bool>) -> ServiceAnswer {
    if !access {
        return ServiceAnswer::AskAccess;
    }
    match allowed {
        Some(true) => ServiceAnswer::Continue,
        Some(false) => ServiceAnswer::NameService,
        None => ServiceAnswer::Retry,
    }
}

// Rule — Only the same admission mark on an open account permits a fetched access to be stored.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures may_publish_rule(before, now, erasing, result)))]
pub fn may_publish(before: &str, now: Option<&str>, erasing: bool) -> bool {
    !erasing && matches!(now, Some(mark) if mark == before)
}

// Rule — The app can end only its named key for a covered parent under a live claim when approval is needed and the owner has no working access.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures app_may_end_key_rule(approval_needed, key_named, same_issuer, parent_covers, claim_held, access, result)
))]
pub fn app_may_end_key(
    approval_needed: bool,
    key_named: bool,
    same_issuer: bool,
    parent_covers: bool,
    claim_held: bool,
    access: Option<StoredAccess>,
) -> bool {
    approval_needed
        && key_named
        && same_issuer
        && parent_covers
        && claim_held
        && matches!(access, Some(StoredAccess::Absent | StoredAccess::UsedUp))
}

// Rule — A stored handle always has a short token alongside it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures complete_row_rule(handle, token, result)))]
pub fn complete_row(handle: bool, token: bool) -> bool {
    !handle || token
}

// Rule — After the first pass only a handle that is still due needs another renewal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renew_again_rule(renewal, due, result)))]
pub fn renew_again(renewal: Renewal, due: bool) -> bool {
    due && matches!(renewal, Renewal::Handle)
}

// Rule — A new access needs a short bearer, exactly the five requested scopes, valid service names and neither an error nor a refresh token.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures complete_access_rule(error, refresh, bearer, lifetime, token, count, scopes, services, result)
))]
pub fn complete_access(
    error: bool,
    refresh: bool,
    bearer: bool,
    lifetime: u64,
    token: bool,
    count: usize,
    scopes: [bool; 5],
    services: bool,
) -> bool {
    !error
        && !refresh
        && bearer
        && matches!(lifetime, 1..=300)
        && token
        && count == 5
        && scopes[0]
        && scopes[1]
        && scopes[2]
        && scopes[3]
        && scopes[4]
        && services
}

// Rule — Renewal needs a complete short bearer on success and any token field contradicts a refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures token_evidence_rule(status, access, bearer, issued, lifetime, refresh, result)
))]
pub fn token_evidence(
    status: u16,
    access: Option<bool>,
    bearer: Option<bool>,
    issued: Option<bool>,
    lifetime: Option<u64>,
    refresh: bool,
) -> bool {
    match status {
        200 => {
            matches!(access, Some(true))
                && matches!(bearer, Some(true))
                && !matches!(issued, Some(false))
                && matches!(lifetime, Some(1..=300))
                && !refresh
        }
        400 => {
            access.is_some()
                || bearer.is_some()
                || issued.is_some()
                || lifetime.is_some()
                || refresh
        }
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum AccessIdentity<'a> {
    Binding { id: &'a [u8], key: &'a [u8] },
    Token { generation: u64, access: &'a [u8] },
}

// Rule — Startup follows the same owner and incarnation with either the same binding and signing key or the exact token and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures same_access_rule(owner, subject, initial, current, before, now, result)
))]
pub fn same_access(
    owner: &str,
    subject: &str,
    initial: &str,
    current: &str,
    before: AccessIdentity<'_>,
    now: AccessIdentity<'_>,
) -> bool {
    use AccessIdentity::*;
    if owner != subject || initial != current {
        return false;
    }
    match (before, now) {
        (
            Binding { id, key },
            Binding {
                id: other,
                key: proof,
            },
        ) => id == other && key == proof,
        (
            Token { generation, access },
            Token {
                generation: at,
                access: token,
            },
        ) => generation == at && access == token,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErasureReturn {
    Continue,
    Warn,
    Retry,
}

// Rule — Erasure continues after an attempt or an absent binding, warns on permanent damage and retries all other failures.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures after_return_rule(absent, attempted, damaged, result)
))]
pub fn after_return(absent: bool, attempted: bool, damaged: bool) -> ErasureReturn {
    if absent || attempted {
        ErasureReturn::Continue
    } else if damaged {
        ErasureReturn::Warn
    } else {
        ErasureReturn::Retry
    }
}
