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

mod input;
pub use input::*;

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

// Rule — The bearer token type is exactly six ASCII letters, ignoring case.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_type_rule(bytes, result)))]
pub fn binding_type_is_bearer(bytes: &[u8]) -> bool {
    bytes.len() == 6
        && matches!(bytes[0], b'B' | b'b')
        && matches!(bytes[1], b'E' | b'e')
        && matches!(bytes[2], b'A' | b'a')
        && matches!(bytes[3], b'R' | b'r')
        && matches!(bytes[4], b'E' | b'e')
        && matches!(bytes[5], b'R' | b'r')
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
            stored,
            present,
            text,
            stage,
        } => {
            if matches!(stored, Some(value) if value != Some(owner)) {
                return InvalidOwner;
            }
            if stored.is_none() || !present {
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
            fence,
            closed,
            expected,
        } => {
            if matches!(expected, SignInSubject::Unfenced) {
                return Refuse;
            }
            let held = match fence {
                MarkFence::Matched(count) => count == 1,
                MarkFence::Stored(now) => may_publish(before, now, false),
            };
            if !held || matches!(closed, Some(true)) {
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
            let scopes = body.scopes;
            let (mut openid, mut profile, mut email, mut roles, mut proxy) =
                (false, false, false, false, false);
            let mut i = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant i <= scopes.len(),
                    openid == has_scope(scopes@, "openid", i as int),
                    profile == has_scope(scopes@, "profile", i as int),
                    email == has_scope(scopes@, "email", i as int),
                    roles == has_scope(scopes@, "roles", i as int),
                    proxy == has_scope(scopes@, "proxy", i as int),
                decreases scopes.len() - i,
            ))]
            while i < scopes.len() {
                let name = scopes[i];
                openid = openid || name == "openid";
                profile = profile || name == "profile";
                email = email || name == "email";
                roles = roles || name == "roles";
                proxy = proxy || name == "proxy";
                i += 1;
            }
            let mut n = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant n <= body.services.len(),
                    forall |j: int| 0 <= j < n ==> (#[trigger] body.services@[j])@.len() > 0,
                decreases body.services.len() - n,
            ))]
            while n < body.services.len() && !body.services[n].is_empty() {
                n += 1;
            }
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                if n < body.services.len() {
                    assert(body.services@[n as int]@.len() == 0);
                }
            }
            let complete = complete_access(
                body.error,
                body.refresh,
                !body.token_type.is_empty() && binding_type_is_bearer(body.token_type),
                body.lifetime,
                !body.token.is_empty() && binding_bytes_are_graphic(body.token),
                scopes.len(),
                [openid, profile, email, roles, proxy],
                n == body.services.len(),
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
            stored,
            id,
            key,
        } => match rows {
            Some(0) => Done,
            Some(1) => match stored {
                Some(value) if value != Some(owner) => InvalidOwner,
                Some(_) if id => Open,
                Some(_) if key => Invalid,
                Some(_) => Done,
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
