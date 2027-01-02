//! Decisions for renewing a person's credential, from admission to publication.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("access_renewal_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenewalPoint {
    Clock {
        present: bool,
        expired: bool,
        near: bool,
        renewable: bool,
    },
    Start {
        forced: bool,
        renewable: bool,
        provider: bool,
        due: bool,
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
        off: bool,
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
        off: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenewalStep {
    Skip,
    Ordinary,
    Force,
    WrongOwner,
    Adopt,
    Invalidate,
    Propagate,
}

// Rule — A forced renewal needs a source. A conflicting owner or a disabled handle takes precedence over using a credential.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_step_rule(point, result)))]
pub fn renewal_step(point: RenewalPoint) -> RenewalStep {
    use RenewalPoint::*;
    use RenewalStep::*;
    match point {
        Clock {
            present,
            expired,
            near,
            renewable,
        } => {
            if present && (if renewable { near } else { expired }) {
                Ordinary
            } else {
                Skip
            }
        }
        Start {
            forced: true,
            renewable,
            ..
        } => {
            if renewable {
                Force
            } else {
                Skip
            }
        }
        Start { provider, due, .. } => {
            if provider && due {
                Ordinary
            } else {
                Skip
            }
        }
        First { handle } => {
            if handle {
                Force
            } else {
                Skip
            }
        }
        Refused { owner: false, .. } => WrongOwner,
        Refused { same: false, .. } => Adopt,
        Refused { renewable, .. } => {
            if renewable {
                Force
            } else {
                Skip
            }
        }
        Acquire {
            handle: true,
            off: true,
            ..
        } => Skip,
        Acquire {
            forced: false,
            token: true,
            ..
        }
        | Resolve {
            ended: true,
            token: true,
        } => Invalidate,
        Acquire { .. } | Resolve { .. } => Ordinary,
        Reread {
            replaced,
            advanced,
            failed,
            handle,
            off,
        } => {
            if replaced || advanced || (failed && handle && off) {
                Adopt
            } else {
                Propagate
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseUpdate {
    Lost,
    Install,
    Handover,
    MissingToken,
    Clear,
}

// Rule — Only the same live lease can install a token, hand over to a retained handle or clear access.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures lease_update_rule(incarnation, generation, holder, live, issued, handover, token, result)
))]
pub fn lease_update(
    incarnation: bool,
    generation: bool,
    holder: bool,
    live: bool,
    issued: bool,
    handover: bool,
    token: bool,
) -> LeaseUpdate {
    if !incarnation || !generation || !holder || !live {
        LeaseUpdate::Lost
    } else if issued {
        LeaseUpdate::Install
    } else if !handover {
        LeaseUpdate::Clear
    } else if token {
        LeaseUpdate::Handover
    } else {
        LeaseUpdate::MissingToken
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerificationPoint {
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
        usable: bool,
    },
    Lookup {
        read: bool,
        poll: bool,
        ordinary: bool,
    },
    Failure {
        publication: bool,
        rejected: bool,
        retryable: bool,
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

// Rule — Only delegated access permits a custody recheck. A live assertion may follow one usable successor of its own handle.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures verification_step_rule(point, result)))]
pub fn verification_step(point: VerificationPoint) -> VerificationStep {
    use VerificationPoint::*;
    use VerificationStep::*;
    match point {
        Capture { valid: false, .. } => Refuse,
        Capture { handle: true, .. } => Binding,
        Capture { usable, .. } => {
            if usable {
                Token
            } else {
                Refuse
            }
        }
        Submission { changed, handle } => {
            if changed && handle {
                Reread
            } else {
                Return
            }
        }
        Successor {
            owner,
            handle,
            successor,
            live,
            usable,
            budget,
        } => {
            if owner && handle && successor && live && usable && budget {
                Verify
            } else {
                Refuse
            }
        }
        Verified { live } => {
            if live {
                Return
            } else {
                Refuse
            }
        }
        Open { owner: false, .. } => Refuse,
        Open { usable, .. } => {
            if usable {
                Verify
            } else {
                Retained
            }
        }
        Lookup {
            ordinary: false, ..
        } => Profile,
        Lookup { poll: true, .. } => Poll,
        Lookup { read, .. } => {
            if read {
                Read
            } else {
                Profile
            }
        }
        Failure {
            publication: true, ..
        } => PublicationChanged,
        Failure { rejected: true, .. } => Rejected,
        Failure { retryable, .. } => {
            if retryable {
                Retry
            } else {
                Refuse
            }
        }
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
        Custody {
            request, receipt, ..
        } => {
            if !request || receipt {
                Require
            } else {
                Return
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExchangePoint {
    Response {
        status: u16,
        handle: bool,
        multipart: bool,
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
    ReadToken,
    End,
    Unavailable,
    Invalid,
    EmptyAccess,
    Unusable,
    Replace,
    Retain,
}

// Rule — Throttling and temporary failures precede grant handling. A sign-in ends only on invalid_grant and keeps its refresh credential when omitted.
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
            status: 200..=299,
            multipart,
            ..
        } => {
            if multipart {
                Invalid
            } else {
                ReadToken
            }
        }
        Response { .. } => Unavailable,
        Refusal { invalid_grant } => {
            if invalid_grant {
                End
            } else {
                Unavailable
            }
        }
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
