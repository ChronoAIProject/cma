//! Admission, publication and return of a personal binding.
//! Each observation is made at one effect boundary. No later read can
//! turn an uncertain insert into a definite refusal.
use crate::person_access::{
    after_return, complete_access, fetch_answer, fetched_handle, may_publish, unconfirmed_write,
    ErasureReturn, FetchAnswer, FetchedHandle, RowState, StoredAccess, UnconfirmedWrite,
};
use crate::rules::increment_auth_counter;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("access_publication_spec.rs");

/// The subject CAS required to publish a sign-in and its retirement wake.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignInSubject<'a> {
    Absent,
    Unfenced,
    Current { incarnation: &'a str, revision: u64 },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Issued<'a> {
    pub error: bool,
    pub refresh: bool,
    pub bearer: bool,
    pub lifetime: u64,
    pub token: &'a [u8],
    pub count: usize,
    pub scopes: [bool; 5],
    pub services: bool,
    pub limited: Option<bool>,
    pub expiry: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Binding<'a> {
    Inspect,
    Created(Option<Issued<'a>>),
    Returning { endpoint: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum MarkRead {
    Initial,
    Memory,
    Winner,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Transaction {
    Written,
    Refused,
    Invalid,
    ConfirmedRetry,
    Uncertain,
    Committed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Return {
    Found,
    Missing,
    Attempted,
    Malformed,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Observation<'a> {
    Unsupported {
        writing: bool,
    },
    /// An absent field is distinct from a present non-string or empty mark.
    Mark {
        owner: bool,
        present: bool,
        text: Option<&'a str>,
        stage: MarkRead,
    },
    Admission {
        closed: bool,
        reuse: bool,
    },
    Prepare {
        mark: &'a str,
        handle: bool,
        expected: SignInSubject<'a>,
    },
    Fence {
        before: &'a str,
        now: Option<&'a str>,
        closed: Option<bool>,
        expected: SignInSubject<'a>,
    },
    Finish {
        admission: bool,
        outcome: Transaction,
    },
    Binding {
        id: &'a [u8],
        purpose: Binding<'a>,
    },
    Offer {
        stored: StoredAccess,
        owner: bool,
        leased: bool,
        valid: bool,
        revision: u64,
        generation: u64,
    },
    /// A definite refusal rules out any late write.
    Write {
        refused: bool,
        uncertain: bool,
    },
    Readback {
        offered: &'a str,
        pending: Option<SignInSubject<'a>>,
        read: Option<RowState<'a>>,
        owner: bool,
        valid: bool,
        stored: Option<&'a str>,
    },
    Winner {
        owner: bool,
        stored: Option<StoredAccess>,
        incarnation: bool,
        pair: bool,
    },
    /// Decoded stores do not acquire a database lease.
    Receipt {
        owner: bool,
        lease: Option<bool>,
    },
    /// A matched snapshot has an exact running receipt and a live lease.
    Selection {
        rows: Option<usize>,
        owner: Option<bool>,
        id: bool,
        key: bool,
    },
    KeyRejected(&'a str),
    Return(Return),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action<'a> {
    InvalidOwner,
    InvalidMark,
    CheckStanding,
    CreateMark,
    UseMark,
    Closed,
    TakeFence,
    Write(SignInSubject<'a>),
    Commit,
    Confirmed,
    RetryTransaction,
    Refuse,
    Invalid,
    Unavailable,
    NoPair,
    CheckToken,
    CheckExpiry,
    Reconcile,
    Accept,
    Insert,
    Replace {
        revision: u64,
        generation: u64,
    },
    WakeAndRead,
    Pending,
    Keep,
    GiveBack,
    CheckAccess {
        wake: bool,
    },
    ReadDecoded,
    Read {
        status: &'static str,
        step: &'static str,
    },
    Open,
    PrepareReturn,
    Delete,
    Done,
    Warn,
}

// Rule — Every supplied byte must be graphic ASCII. Publication checks presence separately for each field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_text_rule(bytes, result)))]
pub fn binding_bytes_are_graphic(bytes: &[u8]) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= bytes.len(),
            forall |k: int| 0 <= k < i ==> 33 <= #[trigger] bytes@[k] <= 126,
        decreases bytes.len() - i,
    ))]
    while i < bytes.len() {
        if bytes[i] < 33 || bytes[i] > 126 {
            return false;
        }
        i += 1;
    }
    true
}

// Rule — Publish only at the admitted owner version, preserve any possible winner and return a displaced binding only after reliable readback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_rule(observation, result)))]
pub fn publication<'a>(observation: Observation<'a>) -> Action<'a> {
    use Action::*;
    match observation {
        Observation::Unsupported { writing } => {
            if writing {
                Refuse
            } else {
                Unavailable
            }
        }
        Observation::Mark {
            owner,
            present,
            text,
            stage,
        } => {
            if !owner {
                return InvalidOwner;
            }
            if !present {
                return if matches!(stage, MarkRead::Initial | MarkRead::Memory) {
                    CreateMark
                } else {
                    Unavailable
                };
            }
            if !matches!(text, Some(value) if !value.is_empty()) {
                return InvalidMark;
            }
            match stage {
                MarkRead::Initial => CheckStanding,
                _ => UseMark,
            }
        }
        Observation::Admission { closed, reuse } => {
            if closed {
                Closed
            } else if reuse {
                UseMark
            } else {
                CreateMark
            }
        }
        Observation::Prepare {
            mark,
            handle,
            expected,
        } => {
            if mark.is_empty() || !handle || matches!(expected, SignInSubject::Unfenced) {
                Refuse
            } else {
                TakeFence
            }
        }
        Observation::Fence {
            before,
            now,
            closed,
            expected,
        } => {
            if matches!(expected, SignInSubject::Unfenced) {
                return Refuse;
            }
            if !may_publish(before, now, closed.unwrap_or(false)) {
                Refuse
            } else if closed.is_none() {
                CheckStanding
            } else {
                Write(expected)
            }
        }
        Observation::Finish { admission, outcome } => match outcome {
            Transaction::Written => Commit,
            Transaction::Committed => Confirmed,
            Transaction::Uncertain => Unavailable,
            Transaction::ConfirmedRetry if admission => RetryTransaction,
            Transaction::Invalid if admission => Invalid,
            Transaction::Refused if admission => Closed,
            _ => Refuse,
        },
        Observation::Binding { id, purpose } => {
            if matches!(purpose, Binding::Returning { endpoint: false }) {
                return Unavailable;
            }
            let dot = id.len() == 1 && id[0] == b'.';
            let parent = id.len() == 2 && id[0] == b'.' && id[1] == b'.';
            if id.is_empty() || dot || parent || !binding_bytes_are_graphic(id) {
                return match purpose {
                    Binding::Inspect | Binding::Created(_) => NoPair,
                    Binding::Returning { .. } => Invalid,
                };
            }
            let body = match purpose {
                Binding::Inspect => return CheckToken,
                Binding::Returning { .. } => return PrepareReturn,
                Binding::Created(None) => return Reconcile,
                Binding::Created(Some(body)) => body,
            };
            let complete = complete_access(
                body.error,
                body.refresh,
                body.bearer,
                body.lifetime,
                !body.token.is_empty() && binding_bytes_are_graphic(body.token),
                body.count,
                body.scopes,
                body.services,
            );
            if !matches!(
                fetch_answer(201, None, complete, body.limited),
                FetchAnswer::Fetched
            ) {
                Reconcile
            } else {
                match body.expiry {
                    None => CheckExpiry,
                    Some(true) => Accept,
                    Some(false) => NoPair,
                }
            }
        }
        Observation::Offer {
            stored,
            owner,
            leased,
            valid,
            revision,
            generation,
        } => {
            match fetched_handle(stored) {
                FetchedHandle::Insert => Insert,
                FetchedHandle::Replace if owner && !leased => {
                    if !valid {
                        return Invalid;
                    }
                    match (
                        increment_auth_counter(revision),
                        increment_auth_counter(generation),
                    ) {
                        (Some(revision), Some(generation)) => Replace {
                            revision,
                            generation,
                        },
                        // Neither counter can leave a compare-and-swap in flight.
                        _ => Reconcile,
                    }
                }
                _ => Reconcile,
            }
        }
        Observation::Write { refused, uncertain } => {
            if refused {
                Reconcile
            } else if uncertain {
                Pending
            } else {
                WakeAndRead
            }
        }
        Observation::Readback {
            offered,
            pending,
            read,
            owner,
            valid,
            stored,
        } => {
            let reliable = match read {
                Some(RowState::Row { .. }) if !owner || !valid => None,
                _ => read,
            };
            let needed = match pending {
                Some(SignInSubject::Unfenced) => return Unavailable,
                Some(SignInSubject::Absent) => Some(RowState::Absent),
                Some(SignInSubject::Current {
                    incarnation,
                    revision,
                }) => Some(RowState::Row {
                    incarnation,
                    revision,
                }),
                None => None,
            };
            match unconfirmed_write(offered, needed, reliable, stored) {
                UnconfirmedWrite::Stored => Keep,
                UnconfirmedWrite::Leave => Unavailable,
                UnconfirmedWrite::GiveBack => GiveBack,
            }
        }
        Observation::Winner {
            owner,
            stored,
            incarnation,
            pair,
        } => match (owner, stored) {
            (true, None) => CheckAccess {
                wake: incarnation && pair,
            },
            (true, Some(StoredAccess::Working)) => Accept,
            _ => Unavailable,
        },
        Observation::Receipt { owner, lease } => match (owner, lease) {
            (true, None) => ReadDecoded,
            (true, Some(true)) => Read {
                status: "running",
                step: "verify_no_residue",
            },
            _ => Unavailable,
        },
        Observation::Selection {
            rows,
            owner,
            id,
            key,
        } => match rows {
            Some(0) => Done,
            Some(1) => match owner {
                Some(false) => InvalidOwner,
                Some(true) if id => Open,
                Some(true) if key => Invalid,
                Some(true) => Done,
                None => Unavailable,
            },
            _ => Unavailable,
        },
        Observation::KeyRejected(name) => {
            if name == "InvalidEncoding"
                || name == "InconsistentComponents"
                || name == "InvalidComponent"
                || name == "PublicKeyIsMissing"
                || name == "VersionNotSupported"
                || name == "WrongAlgorithm"
                || name == "TooSmall"
                || name == "TooLarge"
            {
                Invalid
            } else {
                Unavailable
            }
        }
        Observation::Return(status) => {
            if matches!(status, Return::Found) {
                return Delete;
            }
            match after_return(
                matches!(status, Return::Missing),
                matches!(status, Return::Attempted),
                matches!(status, Return::Malformed),
            ) {
                ErasureReturn::Continue => Done,
                ErasureReturn::Warn => Warn,
                ErasureReturn::Retry => Unavailable,
            }
        }
    }
}
