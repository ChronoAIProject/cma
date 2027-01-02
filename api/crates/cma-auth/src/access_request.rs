//! The next permitted action for a request with verified identity evidence.
use crate::{
    access_gap::{press_step, PressStep},
    person_access::{
        access_step, after_fetch, AccessStep, AccountState, AfterFetch, Caller, FetchAnswer,
        Operation, Renewal, StoredAccess,
    },
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("access_request_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verification {
    Active,
    Rejected,
    Retryable,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestEvent<'a> {
    Route {
        method: &'a str,
        path: &'a str,
        offered: bool,
        has_id: bool,
    },
    Submission(Option<Operation>),
    Refused {
        response: bool,
        guidance: bool,
    },
    Observe(Option<Operation>, Option<Renewal>),
    Attach {
        owner_matches: bool,
    },
    Verified(Verification),
    Enter {
        offered: bool,
        route: Option<Operation>,
    },
    Bearer {
        token: bool,
        agent_key: bool,
        agent_origin: bool,
        personal: bool,
    },
    Owner {
        operation: Operation,
        read_failed: bool,
        verified_owner: bool,
        request_owner: bool,
        renewal: Renewal,
    },
    Refreshed {
        failed: bool,
        offered: bool,
    },
    Proxy {
        working: bool,
        person: bool,
        session: bool,
        turn: bool,
        waiting: bool,
        forwarded: bool,
    },
    Key(Option<bool>),
    Begin {
        operation: Operation,
        caller: Caller,
        stored: StoredAccess,
        same_person: bool,
        has_id: bool,
    },
    Waiting(Option<bool>),
    Mark(Operation, AccountState),
    Standing(Operation, AccountState, bool),
    Reply(Operation, FetchAnswer),
    Published {
        operation: Operation,
        success: bool,
        same_handle: bool,
    },
    Guidance {
        winner: bool,
        link: bool,
    },
    Retry(Option<u64>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestStep {
    Skip,
    Proceed,
    Press,
    RouteTo(Operation, bool),
    As(Caller),
    Propagate,
    RetryVerification,
    Unavailable,
    CheckKey,
    Refresh,
    CheckWaiting,
    ReadMark,
    CheckStanding,
    Closed,
    StandingFailure,
    Fetch,
    After(AfterFetch),
    Adopt { queue: bool, replace: bool },
    UseWinner,
    NameServices,
    Refuse,
    RetryAfter(u64),
}

// Rule — Take the offered route only for verified callers. Require waiting evidence, a mark and open standing in order. A current winner precedes guidance.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures request_step_rule(event, result)
))]
pub fn request_step(event: RequestEvent<'_>) -> RequestStep {
    use RequestEvent::*;
    use RequestStep::*;
    match event {
        Route {
            method,
            path,
            offered,
            has_id,
        } => {
            if method == "POST" && path == "/api/v1/nyxid-access" {
                Press
            } else if !offered {
                Skip
            } else if method == "POST" && (path == "/api/v1/agents" || path == "/api/v1/sandboxes")
            {
                RouteTo(Operation::Create, false)
            } else if method == "POST"
                && (path == "/api/v1/agents/{id}/input"
                    || path == "/api/v1/responses"
                    || path == "/api/v2/responses"
                    || path == "/api/v2/agents/{agent_id}/responses")
            {
                RouteTo(Operation::Message, false)
            } else if method == "GET" && path == "/api/v1/agent-lifecycle/{id}" {
                RouteTo(Operation::WaitingRead, has_id)
            } else {
                Skip
            }
        }
        Submission(Some(Operation::Create | Operation::Message))
        | Refused { response: true, .. }
        | Refused { guidance: true, .. }
        | Observe(Some(Operation::Create), Some(Renewal::Handle))
        | Attach {
            owner_matches: true,
        }
        | Verified(Verification::Active)
        | Enter {
            offered: true,
            route: Some(_),
        } => Proceed,
        Verified(Verification::Retryable) => RetryVerification,
        Verified(Verification::Unavailable) => Unavailable,
        Bearer {
            token: true,
            agent_key: true,
            ..
        }
        | Bearer {
            token: true,
            agent_origin: true,
            ..
        } => As(Caller::Agent),
        Bearer {
            token: true,
            personal: true,
            ..
        } => As(Caller::Person),
        Owner {
            operation: Operation::WaitingRead,
            read_failed: true,
            ..
        } => Skip,
        Owner {
            read_failed: true, ..
        } => Propagate,
        Owner {
            operation: Operation::WaitingRead,
            ..
        } => Proceed,
        Owner {
            verified_owner: true,
            request_owner: true,
            renewal: Renewal::Handle,
            ..
        } => Refresh,
        Owner { .. } => Proceed,
        Refreshed { failed: true, .. } => Unavailable,
        Refreshed { offered: true, .. } => Proceed,
        Proxy { working: true, .. } => Skip,
        Proxy {
            person: true,
            session: false,
            turn: false,
            ..
        } => As(Caller::Away),
        Proxy { person: true, .. } => As(Caller::Person),
        Proxy { waiting: true, .. } => Skip,
        Proxy {
            forwarded: true, ..
        } => CheckKey,
        Proxy { .. } | Key(Some(false)) => As(Caller::Agent),
        Key(Some(true)) => As(Caller::OwnKey),
        Key(None) => Propagate,
        Begin {
            operation,
            caller,
            stored,
            same_person,
            has_id,
        } => match access_step(stored, caller, operation, same_person, AccountState::Open) {
            AccessStep::Fetch if matches!(operation, Operation::WaitingRead) => {
                if has_id {
                    CheckWaiting
                } else {
                    Skip
                }
            }
            AccessStep::Fetch => ReadMark,
            _ => Skip,
        },
        Waiting(Some(true)) => ReadMark,
        Mark(_, AccountState::Closed) | Standing(_, AccountState::Closed, _) => Closed,
        Mark(Operation::WaitingRead, AccountState::Unread)
        | Standing(Operation::WaitingRead, AccountState::Unread, _) => Skip,
        Mark(_, AccountState::Unread) | Standing(_, AccountState::Unread, _) => StandingFailure,
        Mark(_, AccountState::Open) => CheckStanding,
        Standing(_, AccountState::Open, true) => Fetch,
        Reply(operation, answer) => After(after_fetch(operation, answer)),
        Published {
            operation,
            success: true,
            same_handle,
        } => Adopt {
            queue: same_handle,
            replace: !matches!(operation, Operation::WaitingRead),
        },
        Published {
            operation: Operation::WaitingRead,
            ..
        } => Skip,
        Published { .. } => Unavailable,
        Guidance { winner: true, .. } => UseWinner,
        Guidance { link: true, .. } => NameServices,
        Guidance { .. } => Refuse,
        Retry(Some(seconds)) => RetryAfter(seconds),
        Retry(None) => RetryAfter(3),
        _ => Skip,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PressEvent {
    Headers {
        unverified: bool,
        resource: bool,
        token: bool,
        verifier: bool,
        provider: bool,
        off: bool,
    },
    Body(Option<usize>),
    Session(bool),
    Identity {
        rejected: bool,
        verified: bool,
        person: bool,
        session: bool,
    },
    Standing(AccountState),
    Row {
        failed: bool,
        same_owner: bool,
        valid: bool,
    },
    Access {
        off: bool,
        working: bool,
        renewable: bool,
        attempted: bool,
    },
    Live(bool),
    Proof(bool),
    Reply {
        present: bool,
        answer: FetchAnswer,
        retry: Option<u64>,
    },
    Published {
        usable: bool,
        same_handle: bool,
    },
    Dispatch(bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PressAction {
    Deny,
    Unavailable,
    EmptyBody(u64),
    InvalidBody,
    Verify,
    Check,
    Closed,
    Renew,
    VerifyLive,
    Wake,
    CheckProof,
    Mark,
    Publish,
    AccessRequired,
    Retry(u64),
    QueueRenewal,
    Attach,
    ReturnRefusal,
}

// Rule — Require a signed personal session, renew once, then wake only with live access or fetch after a new mark and standing check.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures press_action_rule(event, result)
))]
pub fn press_action(event: PressEvent) -> PressAction {
    use PressAction::*;
    use PressEvent::*;
    match event {
        Headers {
            unverified,
            resource,
            token,
            verifier,
            provider,
            off,
        } => {
            if unverified || resource || !token || !verifier {
                Deny
            } else if !provider || off {
                Unavailable
            } else {
                EmptyBody(2)
            }
        }
        Body(Some(0)) | Session(true) => Verify,
        Body(_) => InvalidBody,
        Session(false) => Deny,
        Identity { rejected: true, .. } => Deny,
        Identity {
            verified: false, ..
        } => Unavailable,
        Identity {
            person: true,
            session: true,
            ..
        } => Check,
        Identity { .. } => Deny,
        Standing(AccountState::Open) => Check,
        Standing(AccountState::Closed) => Closed,
        Standing(AccountState::Unread) => Unavailable,
        Row {
            failed: false,
            same_owner: true,
            valid: true,
        } => Check,
        Row { .. } => Unavailable,
        Access {
            off,
            working,
            renewable,
            attempted,
        } => match press_step(true, true, !off, working, renewable, attempted) {
            PressStep::Renew => Renew,
            PressStep::Wake if attempted => Wake,
            PressStep::Wake => VerifyLive,
            PressStep::Fetch => CheckProof,
            _ => Unavailable,
        },
        Live(true) => Wake,
        Live(false) => Unavailable,
        Proof(true) => Mark,
        Proof(false) => Deny,
        Reply { present: true, .. } => Publish,
        Reply {
            answer: FetchAnswer::AccountClosed,
            ..
        } => Closed,
        Reply {
            answer: FetchAnswer::PersonNeeded | FetchAnswer::ConsentNeeded,
            ..
        } => AccessRequired,
        Reply {
            retry: Some(seconds),
            ..
        } => Retry(seconds),
        Reply { .. } => Retry(3),
        Published { usable: false, .. } => Unavailable,
        Published {
            same_handle: true, ..
        } => QueueRenewal,
        Published { .. } => Wake,
        Dispatch(true) => Attach,
        Dispatch(false) => ReturnRefusal,
    }
}
