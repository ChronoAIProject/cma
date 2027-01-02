//! Decisions for renewing a person's credential, from admission to publication.
use crate::person_access::{self, AccessIdentity, Renewal};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("access_renewal_spec.rs");

// Rule — Keep a missing lease distinct from one with a blank holder, an invalid time or no credential.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fencing_fields_rule(incarnation, lease, token, result)))]
pub fn fencing_fields(
    incarnation: &str,
    lease: Option<(&str, bool)>,
    token: bool,
) -> (bool, Option<(bool, bool, bool)>) {
    let fields = match lease {
        Some((holder, after_epoch)) => Some((!holder.is_empty(), after_epoch, token)),
        None => None,
    };
    (!incarnation.is_empty(), fields)
}

// Rule — A present but blank refresh credential cannot displace a retained binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_source_rule(trimmed, handle, result)))]
pub fn renewal_source(trimmed: Option<&str>, handle: bool) -> Renewal {
    let usable = match trimmed {
        Some(value) => !value.is_empty(),
        None => false,
    };
    person_access::renewal(usable, handle)
}

// Rule — Startup needs a fresh capture of the same credential under the same owner and incarnation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures startup_matches_rule(owner, subject, initial, before, captured, result)
))]
pub fn startup_matches(
    owner: &str,
    subject: &str,
    initial: &str,
    before: AccessIdentity<'_>,
    captured: Option<(&str, AccessIdentity<'_>)>,
) -> bool {
    match captured {
        Some((current, now)) => {
            person_access::same_access(owner, subject, initial, current, before, now)
        }
        None => false,
    }
}

// Rule — Empty or non-graphic access bytes cannot authorize success but still contradict an empty refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures binding_evidence_rule(status, access, bearer, issued, lifetime, refresh, result)
))]
pub fn binding_evidence(
    status: u16,
    access: Option<(bool, bool)>,
    bearer: Option<bool>,
    issued: Option<&str>,
    lifetime: Option<u64>,
    refresh: bool,
) -> bool {
    let valid = match access {
        Some((empty, graphic)) => Some(!empty && graphic),
        None => None,
    };
    let kind = match issued {
        Some(value) => Some(value == "urn:ietf:params:oauth:token-type:access_token"),
        None => None,
    };
    person_access::token_evidence(status, valid, bearer, kind, lifetime, refresh)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenewalPoint {
    Conflict {
        attempts: u8,
    },
    Clock {
        present: bool,
        remaining_nanos: Option<u128>,
        renewable: bool,
    },
    Start {
        forced: bool,
        renewable: bool,
        provider: bool,
        due: Option<bool>,
    },
    First {
        handle: bool,
    },
    Refused {
        owner: bool,
        same: bool,
        renewable: bool,
    },
    Acquire {
        handle: bool,
        off: Option<bool>,
        forced: bool,
        token: bool,
    },
    Resolve {
        ended: bool,
        token: bool,
    },
    Reread {
        replaced: bool,
        advanced: bool,
        failed: bool,
        handle: bool,
        off: Option<bool>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenewalStep {
    Skip,
    CheckDue,
    CheckOffer,
    Ordinary,
    Force,
    WrongOwner,
    Adopt,
    Invalidate,
    Propagate,
}

// Rule — Forced renewal needs a source and skips the initial expiry check. Read the offer only for a handle before a claim or after an unchanged failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_step_rule(point, result)))]
pub fn renewal_step(point: RenewalPoint) -> RenewalStep {
    use RenewalPoint::*;
    use RenewalStep::*;
    match point {
        Conflict { attempts: 0..=31 } => Ordinary,
        Conflict { .. } => Propagate,
        Clock { present: false, .. } => Skip,
        Clock {
            remaining_nanos,
            renewable,
            ..
        } => match remaining_nanos {
            None | Some(0) => Ordinary,
            Some(left) if renewable && left <= 60_000_000_000 => Ordinary,
            _ => Skip,
        },
        Start {
            forced,
            renewable,
            provider,
            due,
        } => match (forced, renewable, provider, due) {
            (true, true, _, _) => Force,
            (false, _, _, None) => CheckDue,
            (false, _, true, Some(true)) => Ordinary,
            _ => Skip,
        },
        First { handle: true } => Force,
        First { .. } => Skip,
        Refused { owner: false, .. } => WrongOwner,
        Refused { same: false, .. } => Adopt,
        Refused {
            renewable: true, ..
        } => Force,
        Refused { .. } => Skip,
        Acquire {
            handle,
            off,
            forced,
            token,
        } => match (handle, off, forced, token) {
            (true, None, _, _) => CheckOffer,
            (true, Some(true), _, _) => Skip,
            (_, _, false, true) => Invalidate,
            _ => Ordinary,
        },
        Resolve {
            ended: true,
            token: true,
        } => Invalidate,
        Resolve { .. } => Ordinary,
        Reread {
            replaced,
            advanced,
            failed,
            handle,
            off,
        } => match (replaced || advanced, failed && handle, off) {
            (true, _, _) | (false, true, Some(true)) => Adopt,
            (false, true, None) => CheckOffer,
            _ => Propagate,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseUpdate {
    Lost,
    CheckExpiry,
    Exhausted,
    Install,
    Handover,
    MissingToken,
    Clear,
}

// Rule — Check expiry only for the current holder. A lost lease precedes counter exhaustion, then an issued token precedes handover or clearing.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures lease_update_rule(incarnation, generation, holder, live, counters, issued, handover, result)
))]
pub fn lease_update(
    incarnation: bool,
    generation: bool,
    holder: bool,
    live: Option<bool>,
    counters: (bool, bool),
    issued: bool,
    handover: Option<bool>,
) -> LeaseUpdate {
    if !crate::renewal_checks::lease_matches(incarnation, generation, holder)
        || matches!(live, Some(false))
    {
        LeaseUpdate::Lost
    } else if live.is_none() {
        LeaseUpdate::CheckExpiry
    } else if !counters.0 || !counters.1 {
        LeaseUpdate::Exhausted
    } else if issued {
        LeaseUpdate::Install
    } else {
        match handover {
            None => LeaseUpdate::Clear,
            Some(true) => LeaseUpdate::Handover,
            Some(false) => LeaseUpdate::MissingToken,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerificationPoint {
    Record {
        handle: bool,
        token: bool,
        fenced: bool,
    },
    Usable {
        live: bool,
        blank: bool,
    },
    Capture {
        valid: bool,
        handle: bool,
        usable: bool,
    },
    Submission {
        changed: bool,
        handle: bool,
    },
    Successor {
        owner: bool,
        handle: bool,
        successor: bool,
        live: bool,
        usable: bool,
        budget: bool,
    },
    Verified {
        live: bool,
    },
    Open {
        owner: bool,
        usable: Option<bool>,
    },
    Lookup {
        read: bool,
        poll: bool,
        ordinary: bool,
    },
    Failure {
        publication: bool,
        rejected: bool,
        transient: bool,
        limited: bool,
        incomplete: bool,
    },
    Evidence {
        owner: bool,
        active: bool,
        ordinary: bool,
        led: bool,
    },
    Custody {
        delegated: bool,
        request: bool,
        receipt: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerificationStep {
    MissingToken,
    CheckToken,
    Refuse,
    Binding,
    Token,
    Return,
    Reread,
    Verify,
    Retained,
    Profile,
    Read,
    Poll,
    PublicationChanged,
    Rejected,
    Retry,
    Invalidate,
    Delegate { remember: bool },
    Inactive { remember: bool },
    Check,
    Require,
}

// Rule — Check the owner before token expiry. Only delegated access permits a custody recheck. A live assertion may follow one usable successor of its own handle.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures verification_step_rule(point, result)))]
pub fn verification_step(point: VerificationPoint) -> VerificationStep {
    use VerificationPoint::*;
    use VerificationStep::*;
    match point {
        Record {
            handle,
            token,
            fenced,
        } => {
            if !person_access::complete_row(handle, token) {
                MissingToken
            } else if fenced {
                Return
            } else {
                Refuse
            }
        }
        Usable {
            live: true,
            blank: false,
        } => Token,
        Usable { .. } => Refuse,
        Capture { valid: false, .. } => Refuse,
        Capture { handle: true, .. } => Binding,
        Capture { usable: true, .. } => Token,
        Capture { .. } => Refuse,
        Submission {
            changed: true,
            handle: true,
        } => Reread,
        Submission { .. } => Return,
        Successor {
            owner,
            handle,
            successor,
            live,
            usable,
            budget,
        } if owner && handle && successor && live && usable && budget => Verify,
        Successor { .. } => Refuse,
        Verified { live: true } => Return,
        Verified { .. } => Refuse,
        Open { owner: false, .. } => Refuse,
        Open { usable: None, .. } => CheckToken,
        Open {
            usable: Some(true), ..
        } => Verify,
        Open { .. } => Retained,
        Lookup {
            ordinary: false, ..
        } => Profile,
        Lookup { poll: true, .. } => Poll,
        Lookup { read: true, .. } => Read,
        Lookup { .. } => Profile,
        Failure {
            publication: true, ..
        } => PublicationChanged,
        Failure { rejected: true, .. } => Rejected,
        Failure {
            transient,
            limited,
            incomplete,
            ..
        } if transient || limited || incomplete => Retry,
        Failure { .. } => Refuse,
        Evidence { owner: false, .. } => Invalidate,
        Evidence {
            active,
            ordinary,
            led,
            ..
        } => {
            let remember = ordinary && led;
            if active {
                Delegate { remember }
            } else {
                Inactive { remember }
            }
        }
        Custody {
            delegated: true, ..
        } => Check,
        Custody { request: false, .. } | Custody { receipt: true, .. } => Require,
        Custody { .. } => Return,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExchangePoint {
    Response {
        status: u16,
        handle: bool,
    },
    ContentType {
        multipart: Option<Option<bool>>,
    },
    Refusal {
        invalid_grant: bool,
    },
    Token {
        access_blank: bool,
        refresh_blank: bool,
        zero_lifetime: bool,
        refresh: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExchangeStep {
    Handle,
    Limited,
    Transient,
    ReadError,
    CheckHeader,
    ReadToken,
    End,
    Unavailable,
    Invalid,
    EmptyAccess,
    Unusable,
    Replace,
    Retain,
}

// Rule — Throttling and temporary failures precede grant handling. Reject unreadable or multipart content before reading a successful sign-in.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exchange_step_rule(point, result)))]
pub fn exchange_step(point: ExchangePoint) -> ExchangeStep {
    use ExchangePoint::*;
    use ExchangeStep::*;
    match point {
        Response { status: 429, .. } => Limited,
        Response {
            status: 502 | 503, ..
        } => Transient,
        Response { handle: true, .. } => Handle,
        Response { status: 400, .. } => ReadError,
        Response {
            status: 200..=299, ..
        } => CheckHeader,
        Response { .. } => Unavailable,
        ContentType {
            multipart: None | Some(Some(false)),
        } => ReadToken,
        ContentType { .. } => Invalid,
        Refusal {
            invalid_grant: true,
        } => End,
        Refusal { .. } => Unavailable,
        Token {
            access_blank: true, ..
        } => EmptyAccess,
        Token {
            refresh_blank: true,
            ..
        }
        | Token {
            zero_lifetime: true,
            ..
        } => Unusable,
        Token { refresh, .. } => {
            if refresh {
                Replace
            } else {
                Retain
            }
        }
    }
}
