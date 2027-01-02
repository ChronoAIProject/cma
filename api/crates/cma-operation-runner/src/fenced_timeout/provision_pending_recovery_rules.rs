//! Live pending recovery for one cold coverage attempt.
//!
//! The caller reads `pending` first. Absence settles with no provider call.
//! A present record reads `recover`. Its error is returned unchanged.
//! `Ok(None)` reserves that same pending payload. `Ok(Some)` and a reserve
//! `Ok` continue to admission. Admission refuses a pending mismatch, the
//! current window id, or any retained request id or window id before it
//! compares identity, duration, and adjacency. The store save stays outside.
//! A missing parent uses another lookup.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provision_pending_recovery_rules_spec.rs");

/// The pending reserve payload stored before the provider call.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingRequest<'a> {
    pub request_id: &'a str,
    pub quote_id: &'a str,
    pub owner_id: &'a str,
    pub sandbox_id: &'a str,
    pub runtime_generation: u64,
    pub operation_id: &'a str,
    pub previous_window_id: Option<&'a str>,
    pub seconds: u64,
    pub running: bool,
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub disk_gib: u32,
}

/// The ids a retained row contributes to the duplicate-window test.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetainedKey<'a> {
    pub request_id: &'a str,
    pub window_id: &'a str,
}

/// A provider window. `R` is the caller's original receipt, unchanged.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct LiveWindow<'a, R> {
    pub request_id: &'a str,
    pub quote_id: &'a str,
    pub window_id: &'a str,
    pub owner_id: &'a str,
    pub sandbox_id: &'a str,
    pub runtime_generation: u64,
    pub running: bool,
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub disk_gib: u32,
    pub covered_from: u64,
    pub covered_until: u64,
    pub receipt: &'a R,
}

impl<'a, R> Copy for LiveWindow<'a, R> {}

impl<'a, R> Clone for LiveWindow<'a, R> {
    fn clone(&self) -> Self {
        *self
    }
}

/// What `recover_pending` has already read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PendingLookup<'a, R, E> {
    NoPending,
    Recovered {
        pending: PendingRequest<'a>,
        found: Result<Option<LiveWindow<'a, R>>, &'a E>,
    },
    Reserved {
        pending: PendingRequest<'a>,
        reserved: Result<LiveWindow<'a, R>, &'a E>,
    },
}

impl<'a, R, E> Copy for PendingLookup<'a, R, E> {}

impl<'a, R, E> Clone for PendingLookup<'a, R, E> {
    fn clone(&self) -> Self {
        *self
    }
}

/// The next provider effect, or the original error, or the window to admit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LookupAction<'a, R, E> {
    Settled,
    Failed(&'a E),
    Reserve(PendingRequest<'a>),
    Admit {
        pending: PendingRequest<'a>,
        window: LiveWindow<'a, R>,
    },
}

impl<'a, R, E> Copy for LookupAction<'a, R, E> {}

impl<'a, R, E> Clone for LookupAction<'a, R, E> {
    fn clone(&self) -> Self {
        *self
    }
}

/// The state `adopt_pending` reads with the request and the receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct WindowAdmission<'a, R> {
    pub request: PendingRequest<'a>,
    pub receipt: LiveWindow<'a, R>,
    pub pending: Option<PendingRequest<'a>>,
    pub current: Option<LiveWindow<'a, R>>,
    pub retained: &'a [RetainedKey<'a>],
    pub coverage_start: u64,
}

impl<'a, R> Copy for WindowAdmission<'a, R> {}

impl<'a, R> Clone for WindowAdmission<'a, R> {
    fn clone(&self) -> Self {
        *self
    }
}

/// Refuse with the caller's text, or adopt the original receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AdmissionAction<'a, R> {
    Invalid(&'static str),
    Adopt {
        coverage_start: u64,
        receipt: LiveWindow<'a, R>,
    },
}

impl<'a, R> Copy for AdmissionAction<'a, R> {}

impl<'a, R> Clone for AdmissionAction<'a, R> {
    fn clone(&self) -> Self {
        *self
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures equal == (left@ == right@)))]
fn same_text(left: &str, right: &str) -> bool {
    left == right
}

#[cfg_attr(verus_keep_ghost, verus_spec(empty => ensures empty == (text@.len() == 0)))]
fn blank(text: &str) -> bool {
    text.is_empty()
}

#[cfg_attr(
    verus_keep_ghost,
    verus_spec(equal => ensures equal == same_previous(left, right))
)]
fn previous_agrees(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => same_text(left, right),
        (None, None) => true,
        _ => false,
    }
}

#[cfg_attr(
    verus_keep_ghost,
    verus_spec(equal => ensures equal == same_request_spec(saved, request))
)]
fn same_request(saved: PendingRequest<'_>, request: PendingRequest<'_>) -> bool {
    same_text(saved.request_id, request.request_id)
        && same_text(saved.quote_id, request.quote_id)
        && same_text(saved.owner_id, request.owner_id)
        && same_text(saved.sandbox_id, request.sandbox_id)
        && saved.runtime_generation == request.runtime_generation
        && same_text(saved.operation_id, request.operation_id)
        && previous_agrees(saved.previous_window_id, request.previous_window_id)
        && saved.seconds == request.seconds
        && saved.running == request.running
        && saved.cpu_millis == request.cpu_millis
        && saved.memory_mib == request.memory_mib
        && saved.disk_gib == request.disk_gib
}

#[cfg_attr(
    verus_keep_ghost,
    verus_spec(found => ensures found == retained_any(rows@, request_id, window_id))
)]
fn retained_clash(rows: &[RetainedKey<'_>], request_id: &str, window_id: &str) -> bool {
    let mut index: usize = 0;
    #[cfg_attr(
        verus_keep_ghost,
        verus_spec(invariant
            index <= rows.len(),
            retained_prefix_clear(rows@, index as int, request_id, window_id),
            decreases rows.len() - index,
        )
    )]
    while index < rows.len() {
        if rows[index].request_id == request_id || rows[index].window_id == window_id {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(retained_hit(rows@, index as int, request_id, window_id));
                assert(retained_any(rows@, request_id, window_id)) by {
                    assert(retained_hit(rows@, index as int, request_id, window_id));
                };
            }
            return true;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(retained_prefix_clear(rows@, index as int + 1, request_id, window_id));
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(text => ensures text == NOT_NEW))]
fn not_new_text() -> &'static str {
    "pending receipt is not a new retained window"
}

#[cfg_attr(verus_keep_ghost, verus_spec(text => ensures text == DIFFERS))]
fn differs_text() -> &'static str {
    "receipt differs from persisted request or coverage"
}

#[cfg_attr(
    verus_keep_ghost,
    verus_spec(ok => ensures ok == receipt_ok_spec(request, receipt, previous))
)]
fn receipt_ok<R>(
    request: PendingRequest<'_>,
    receipt: LiveWindow<'_, R>,
    previous: Option<LiveWindow<'_, R>>,
) -> bool {
    let identity = same_text(receipt.request_id, request.request_id)
        && same_text(receipt.quote_id, request.quote_id)
        && same_text(receipt.owner_id, request.owner_id)
        && same_text(receipt.sandbox_id, request.sandbox_id)
        && receipt.runtime_generation == request.runtime_generation
        && receipt.running == request.running
        && receipt.cpu_millis == request.cpu_millis
        && receipt.memory_mib == request.memory_mib
        && receipt.disk_gib == request.disk_gib
        && !blank(receipt.window_id);
    let duration = match receipt.covered_until.checked_sub(receipt.covered_from) {
        Some(span) => span > 0 && span <= request.seconds,
        None => false,
    };
    let follows = match previous {
        None => true,
        Some(prior) => {
            receipt.covered_from >= prior.covered_until
                && (prior.runtime_generation != request.runtime_generation
                    || receipt.covered_from == prior.covered_until)
        }
    };
    identity && duration && follows
}

/// Rule — Branch a live pending lookup on absence, the provider error, an absent receipt, or a present window.
#[cfg_attr(
    verus_keep_ghost,
    verus_spec(action => ensures provision_pending_lookup_result(observed, action))
)]
pub fn provision_pending_lookup<'a, R, E>(
    observed: PendingLookup<'a, R, E>,
) -> LookupAction<'a, R, E> {
    match observed {
        PendingLookup::NoPending => LookupAction::Settled,
        PendingLookup::Recovered { pending, found } => match found {
            Err(error) => LookupAction::Failed(error),
            Ok(None) => LookupAction::Reserve(pending),
            Ok(Some(window)) => LookupAction::Admit { pending, window },
        },
        PendingLookup::Reserved { pending, reserved } => match reserved {
            Err(error) => LookupAction::Failed(error),
            Ok(window) => LookupAction::Admit { pending, window },
        },
    }
}

/// Rule — Admit a pending window only after the retained-window check, then identity, duration, and adjacency.
#[cfg_attr(
    verus_keep_ghost,
    verus_spec(action => ensures provision_window_admission_result(view, action))
)]
pub fn provision_window_admission<'a, R>(view: WindowAdmission<'a, R>) -> AdmissionAction<'a, R> {
    let pending_ok = match view.pending {
        Some(saved) => same_request(saved, view.request),
        None => false,
    };
    let current_clash = match view.current {
        Some(window) => same_text(window.window_id, view.receipt.window_id),
        None => false,
    };
    let clash = retained_clash(
        view.retained,
        view.receipt.request_id,
        view.receipt.window_id,
    );
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(pending_ok == pending_matches(view));
        assert(current_clash == current_clashes(view));
        assert(clash == retained_any(view.retained@, view.receipt.request_id, view.receipt.window_id));
        assert((!pending_ok || current_clash || clash) == not_new(view));
    }
    if !pending_ok || current_clash || clash {
        return AdmissionAction::Invalid(not_new_text());
    }
    if !receipt_ok(view.request, view.receipt, view.current) {
        return AdmissionAction::Invalid(differs_text());
    }
    let coverage_start = match view.current {
        None => view.receipt.covered_from,
        Some(previous) => {
            if previous.runtime_generation != view.receipt.runtime_generation {
                view.receipt.covered_from
            } else {
                view.coverage_start
            }
        }
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(!not_new(view));
        assert(receipt_ok_spec(view.request, view.receipt, view.current));
        assert(coverage_start == coverage_start_of(view));
        assert(adopted(view, coverage_start, view.receipt));
    }
    AdmissionAction::Adopt {
        coverage_start,
        receipt: view.receipt,
    }
}
