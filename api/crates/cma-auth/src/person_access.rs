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
pub enum AccountState {
    Open,
    Closed,
    Unread,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessStep {
    Use,
    Fetch,
    Refuse,
    Retry,
}

// Rule — Use a working access, ask for one only on an open account, and never decide on an unread account.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures access_step_rule(renewal, usable, standing, result)
))]
pub fn access_step(renewal: Renewal, usable: bool, standing: AccountState) -> AccessStep {
    match standing {
        AccountState::Closed => AccessStep::Refuse,
        AccountState::Unread => AccessStep::Retry,
        AccountState::Open => {
            if usable || !matches!(renewal, Renewal::Absent) {
                AccessStep::Use
            } else {
                AccessStep::Fetch
            }
        }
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
    Unclear,
}

// Rule — Remember only the two named answers, each for its own short time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures may_ask_rule(last, result)))]
pub fn may_ask(last: Option<(FetchAnswer, u64)>) -> bool {
    match last {
        Some((FetchAnswer::NotOffered, age)) => age >= 300,
        Some((FetchAnswer::ConsentNeeded, age)) => age >= 5,
        _ => true,
    }
}

// Rule — Only the exact named answers decide. Everything else stays unclear.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures fetch_answer_rule(status, code, handle, result)
))]
pub fn fetch_answer(status: u16, code: Option<&str>, handle: bool) -> FetchAnswer {
    #[cfg(verus_keep_ghost)]
    proof! { reveal_answer_codes(); }
    match (status, code) {
        (201, _) if handle => FetchAnswer::Fetched,
        (404 | 405, _) => FetchAnswer::NotOffered,
        (400, Some(code)) if code == "invalid_proof" => FetchAnswer::ProofRefused,
        (403, Some(code)) if code == "person_required" => FetchAnswer::PersonNeeded,
        (403, Some(code)) if code == "exchange_not_allowed" => FetchAnswer::NotOffered,
        (409, Some(code)) if code == "consent_required" => FetchAnswer::ConsentNeeded,
        (409, Some(code)) if code == "account_inactive" => FetchAnswer::AccountClosed,
        (409, Some(code)) if code == "proof_used" => FetchAnswer::ProofRefused,
        _ => FetchAnswer::Unclear,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandleAnswer {
    Token,
    Ended,
    Unclear,
}

// Rule — Only an exact invalid_grant ends the handle. A lost, limited or broken answer keeps it.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures handle_answer_rule(status, code, token, result)
))]
pub fn handle_answer(status: u16, code: Option<&str>, token: bool) -> HandleAnswer {
    if status == 200 {
        return if token {
            HandleAnswer::Token
        } else {
            HandleAnswer::Unclear
        };
    }
    match code {
        Some(code) if status == 400 && code == "invalid_grant" => HandleAnswer::Ended,
        _ => HandleAnswer::Unclear,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoredAccess {
    Absent,
    UsedUp,
    Working,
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
