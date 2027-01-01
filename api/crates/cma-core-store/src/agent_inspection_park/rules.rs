//! Decide whether one persisted inspection park still holds its Agent's work.

use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// One stored number with its exact width.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum ParkNumber {
    Absent,
    Int32(i32),
    Int64(i64),
    Other,
}

/// One optional stored flag. Only a boolean is a value.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum ParkFlag {
    Absent,
    Value(bool),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum ParkDate {
    Absent,
    At,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoredParkFlags {
    pub inspection_confirmed: ParkFlag,
    pub retry: ParkFlag,
    pub retry_claimed: ParkFlag,
    pub probe_spent: ParkFlag,
    pub probe_at: ParkDate,
}

/// The decoded progress of one park.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParkFlags {
    pub inspection_confirmed: bool,
    pub retry: bool,
    pub retry_claimed: bool,
    pub probe_spent: bool,
    pub probe_pending: bool,
}

/// The stored operation envelope of an Agent row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum ParkEnvelope {
    Absent,
    Document { fields: usize, fence: ParkNumber },
    Other,
}

/// A park that names a retained conversation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RetainedMarker<'a> {
    pub fence: ParkNumber,
    pub originating_fence: ParkNumber,
    pub generation: ParkNumber,
    pub revision: ParkNumber,
    pub epoch: ParkNumber,
    pub conversation: Option<&'a [u8]>,
    pub conversation_generation: ParkNumber,
    pub settled_fence: ParkNumber,
}

/// One stored text. A value of another type is present but unreadable.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum ParkText<'a> {
    Absent,
    Text(&'a str),
    Other,
}

/// A park that names a numbered operation or an earlier work step.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReplacedMarker<'a> {
    pub connection_present: bool,
    pub id: ParkText<'a>,
    /// The identity derived from this marker's operation, origin and generation.
    pub derived_id: Option<&'a str>,
    pub id_is_uuid: bool,
    pub fence: ParkNumber,
    pub operation: ParkText<'a>,
    pub originating_fence: ParkNumber,
    pub generation: ParkNumber,
    pub step: ParkText<'a>,
    pub attempts: ParkNumber,
    pub ready_at: ParkText<'a>,
}

/// One stored value beside the current one. The rule compares both itself.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ParkPair<'a, T> {
    pub stored: Option<&'a T>,
    pub current: Option<&'a T>,
}

/// An earlier park with the conversation and binding that it names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PriorRetained<'a, T> {
    pub marker: &'a T,
    pub connection: Option<&'a T>,
    pub binding: &'a T,
    pub flags: ParkFlags,
}

/// The refusal reported now for a retained conversation and its binding.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CurrentRetained<'a, T> {
    pub marker: &'a T,
    pub connection: &'a T,
    pub binding: &'a T,
}

/// An earlier numbered park.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PriorNumbered<'a, T> {
    pub marker: &'a T,
    pub flags: ParkFlags,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryPlan {
    Proceed,
    Retire,
    ConsumeRetry,
    ConsumeProbe,
    Hold,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefusalPlan {
    Replay,
    Park { probe_spent: bool, probe: bool },
}

/// The marker fields that an ordinary claim compares.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ClaimMarker<'a> {
    pub version: Option<i64>,
    pub inspection_confirmed: Option<bool>,
    pub id_present: bool,
    pub operation: Option<&'a str>,
    pub fence: Option<i64>,
    pub originating_fence: Option<i64>,
    pub retry: Option<bool>,
    pub probe_at_ms: Option<i64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimPlan {
    Proceed,
    Hold,
    Retry,
    Probe { at_ms: i64 },
}

/// How a park query selects Agent rows.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParkFilter {
    Unfiltered,
    Parked,
    Others,
}

// Rule — Disabled parking adds no condition; otherwise select the parked rows or all others.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_park_filter_rule(enabled, matching, result)))]
pub fn park_filter(enabled: bool, matching: bool) -> ParkFilter {
    if !enabled {
        ParkFilter::Unfiltered
    } else if matching {
        ParkFilter::Parked
    } else {
        ParkFilter::Others
    }
}

// Rule — A readable park has version 1, a UUID identity and a named runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_park_readable_rule(version, id_is_uuid, runtime@, result)))]
pub fn park_readable(version: ParkNumber, id_is_uuid: bool, runtime: &[u8]) -> bool {
    matches!(version, ParkNumber::Int32(1) | ParkNumber::Int64(1))
        && id_is_uuid
        && runtime.len() != 0
}

// Rule — A stored operation or work step makes the park a replaced one, whatever its type.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_park_kind_rule(operation, step, result)))]
pub fn park_replaced(operation: ParkText<'_>, step: ParkText<'_>) -> bool {
    !matches!(operation, ParkText::Absent) || !matches!(step, ParkText::Absent)
}

// Rule — An absent flag is false, and one flag or date of another type refuses the park.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_park_flags_rule(stored, result)))]
pub fn read_flags(stored: &StoredParkFlags) -> Option<ParkFlags> {
    let probe_pending = match stored.probe_at {
        ParkDate::Absent => false,
        ParkDate::At => true,
        ParkDate::Other => return None,
    };
    let inspection_confirmed = match stored.inspection_confirmed {
        ParkFlag::Absent => false,
        ParkFlag::Value(value) => value,
        ParkFlag::Other => return None,
    };
    let retry = match stored.retry {
        ParkFlag::Absent => false,
        ParkFlag::Value(value) => value,
        ParkFlag::Other => return None,
    };
    let retry_claimed = match stored.retry_claimed {
        ParkFlag::Absent => false,
        ParkFlag::Value(value) => value,
        ParkFlag::Other => return None,
    };
    let probe_spent = match stored.probe_spent {
        ParkFlag::Absent => false,
        ParkFlag::Value(value) => value,
        ParkFlag::Other => return None,
    };
    Some(ParkFlags {
        inspection_confirmed,
        retry,
        retry_claimed,
        probe_spent,
        probe_pending,
    })
}

// Rule — A retained connection needs a named conversation and an envelope that is absent or holds only a positive fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_park_connection_rule(conversation, generation, envelope, result)))]
pub fn settled_connection_fence(
    conversation: Option<&[u8]>,
    generation: ParkNumber,
    envelope: ParkEnvelope,
) -> Option<i64> {
    let named = match conversation {
        Some(conversation) => conversation.len() != 0,
        None => false,
    };
    if !named || matches!(generation, ParkNumber::Absent) {
        return None;
    }
    match envelope {
        ParkEnvelope::Absent => Some(0),
        ParkEnvelope::Document { fields: 1, fence } => match fence {
            ParkNumber::Int64(fence) if fence > 0 => Some(fence),
            ParkNumber::Int32(fence) if fence > 0 => Some(fence as i64),
            _ => None,
        },
        _ => None,
    }
}

// Rule — A retained park has no operation fence, complete positive coordinates, and confirmation only after its consumed retry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_park_retained_rule(marker, flags, result)))]
pub fn retained_marker_valid(marker: &RetainedMarker<'_>, flags: &ParkFlags) -> bool {
    let coordinates = matches!(marker.fence, ParkNumber::Absent)
        && matches!(marker.originating_fence, ParkNumber::Absent)
        && matches!(marker.generation, ParkNumber::Int64(value) if value > 0)
        && matches!(marker.revision, ParkNumber::Int64(value) if value >= 0)
        && matches!(marker.epoch, ParkNumber::Int64(value) if value > 0)
        && matches!(marker.settled_fence, ParkNumber::Int64(value) if value >= 0);
    let generation = match marker.conversation_generation {
        ParkNumber::Int32(value) => value >= 0,
        ParkNumber::Int64(value) => value >= 0,
        _ => false,
    };
    let named = match marker.conversation {
        Some(conversation) => conversation.len() != 0,
        None => false,
    };
    coordinates
        && generation
        && named
        && (!flags.inspection_confirmed || (flags.retry_claimed && flags.probe_spent))
}

// Rule — An earlier work-step park names one of the stored steps.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_park_step_rule(step, result)))]
pub fn known_step(step: &str) -> bool {
    step == "install_skill"
        || step == "wait_for_workspace"
        || step == "add_worktree"
        || step == "materialize_home"
        || step == "open_conversation"
        || step == "publish_ready"
        || step == "publish_connection"
        || step == "dispatch_first_message"
        || step == "fence_interaction"
        || step == "close_process"
        || step == "publish_stopped"
        || step == "ensure_process_closed"
        || step == "remove_home"
        || step == "remove_worktree"
        || step == "publish_deleted"
        || step == "restart_conversation"
        || step == "restart_teardown"
        || step == "none"
}

// Rule — A replaced park is either a numbered operation with its derived identity or a complete earlier work step.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_park_replaced_rule(marker, result)))]
pub fn replaced_marker_valid(marker: &ReplacedMarker<'_>) -> bool {
    let (ParkText::Text(id), ParkNumber::Int64(fence)) = (marker.id, marker.fence) else {
        return false;
    };
    if marker.connection_present {
        return false;
    }
    match marker.operation {
        ParkText::Text(_) => {
            matches!(marker.step, ParkText::Absent)
                && matches!(marker.originating_fence, ParkNumber::Int64(origin) if 1 <= origin && origin <= fence)
                && matches!(marker.generation, ParkNumber::Int64(_))
                && marker.derived_id == Some(id)
        }
        ParkText::Other => false,
        ParkText::Absent => {
            let step = match marker.step {
                ParkText::Text(step) => known_step(step),
                _ => false,
            };
            step && fence > 0
                && marker.id_is_uuid
                && matches!(marker.attempts, ParkNumber::Int64(attempts) if 0 <= attempts && attempts <= 4_294_967_295)
                && matches!(marker.ready_at, ParkText::Text(_))
                && matches!(marker.originating_fence, ParkNumber::Absent)
                && matches!(marker.generation, ParkNumber::Absent)
        }
    }
}

// Rule — A new observation follows the stored positive generation, or starts at 1 when none is stored.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_park_generation_rule(previous, result)))]
pub fn next_generation(previous: ParkNumber) -> Option<i64> {
    match previous {
        ParkNumber::Absent => Some(1),
        ParkNumber::Int64(value) if value > 0 => value.checked_add(1),
        _ => None,
    }
}

// Rule — An observation identity needs a named operation, its original fence and a positive generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_park_key_rule(operation@, fence, generation, result)))]
pub fn observation_key_accepted(operation: &[u8], fence: u64, generation: i64) -> bool {
    operation.len() != 0 && fence != 0 && generation > 0
}

// Rule — A retained identity needs a named conversation, its nonnegative generation and a positive observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_park_retained_key_rule(conversation, runtime, generation, result)))]
pub fn retained_key_accepted(
    conversation: Option<&[u8]>,
    runtime: ParkNumber,
    generation: i64,
) -> bool {
    let runtime = match runtime {
        ParkNumber::Int64(value) => value >= 0,
        ParkNumber::Int32(value) => value >= 0,
        _ => false,
    };
    let named = match conversation {
        Some(conversation) => conversation.len() != 0,
        None => false,
    };
    named && runtime && generation > 0
}

// Rule — Two optional stored values agree when both are absent or when their own comparison accepts them.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    requires forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        forall |left: &'a T, right: &'a T, yes: bool| !(#[trigger] equal.ensures((left, right), yes) && equal.ensures((left, right), !yes)),
    ensures inspection_park_same_rule(pair, equal, same),
))]
pub fn same_stored<'a, T, F: Fn(&'a T, &'a T) -> bool>(pair: &ParkPair<'a, T>, equal: F) -> bool {
    match (pair.stored, pair.current) {
        (None, None) => true,
        (Some(stored), Some(current)) => equal(stored, current),
        _ => false,
    }
}

// Rule — Two parks agree on a list of fields only when the comparison accepts every one of them.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    requires forall |left: &'a T, right: &'a T, field: &'static str| #[trigger] equal.requires((left, right, field)),
        forall |left: &'a T, right: &'a T, field: &'static str, yes: bool| !(#[trigger] equal.ensures((left, right, field), yes) && equal.ensures((left, right, field), !yes)),
    ensures inspection_park_fields_rule(stored, current, fields@, equal, same),
))]
pub fn same_fields<'a, T, F: Fn(&'a T, &'a T, &'static str) -> bool>(
    stored: &'a T,
    current: &'a T,
    fields: &[&'static str],
    equal: F,
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= fields.len(),
            forall |left: &'a T, right: &'a T, field: &'static str| #[trigger] equal.requires((left, right, field)),
            forall |i: int| 0 <= i < index ==> equal.ensures((stored, current, #[trigger] fields@[i]), true),
        decreases fields.len() - index
    ))]
    while index < fields.len() {
        if !equal(stored, current, fields[index]) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A park holds a retained conversation only when it names this conversation and this binding.
#[cfg_attr(verus_keep_ghost, verus_spec(held =>
    requires forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        forall |left: &'a T, right: &'a T, yes: bool| !(#[trigger] equal.ensures((left, right), yes) && equal.ensures((left, right), !yes)),
    ensures inspection_park_holds_rule(prior, connection, binding, equal, held),
))]
pub fn holds_retained<'a, T, F: Copy + Fn(&'a T, &'a T) -> bool>(
    prior: &PriorRetained<'a, T>,
    connection: &'a T,
    binding: &'a T,
    equal: F,
) -> bool {
    let connections = ParkPair {
        stored: prior.connection,
        current: Some(connection),
    };
    let same_binding = equal(prior.binding, binding);
    same_stored(&connections, equal) && same_binding
}

// Rule — Only a park of this exact conversation and binding holds recovery; confirmation, then a retry, then a probe releases it.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        forall |left: &'a T, right: &'a T, yes: bool| !(#[trigger] equal.ensures((left, right), yes) && equal.ensures((left, right), !yes)),
    ensures inspection_park_recovery_rule(prior, connection, binding, equal, result),
))]
pub fn recovery_plan<'a, T, F: Copy + Fn(&'a T, &'a T) -> bool>(
    prior: Option<&PriorRetained<'a, T>>,
    connection: &'a T,
    binding: &'a T,
    equal: F,
) -> RecoveryPlan {
    match prior {
        Some(prior) if holds_retained(prior, connection, binding, equal) => {
            if prior.flags.inspection_confirmed {
                RecoveryPlan::Retire
            } else if prior.flags.retry {
                RecoveryPlan::ConsumeRetry
            } else if prior.flags.probe_pending {
                RecoveryPlan::ConsumeProbe
            } else {
                RecoveryPlan::Hold
            }
        }
        _ => RecoveryPlan::Proceed,
    }
}

// Rule — A repeated refusal keeps its park; a new park schedules one probe only for a temporary failure without an earlier probe.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        forall |left: &'a T, right: &'a T, field: &'static str| #[trigger] same_field.requires((left, right, field)),
        forall |left: &'a T, right: &'a T, yes: bool| !(#[trigger] equal.ensures((left, right), yes) && equal.ensures((left, right), !yes)),
        forall |left: &'a T, right: &'a T, field: &'static str, yes: bool| !(#[trigger] same_field.ensures((left, right, field), yes) && same_field.ensures((left, right, field), !yes)),
    ensures inspection_park_refusal_rule(prior, current, equal, same_field, reason, result),
))]
pub fn retained_refusal<
    'a,
    T,
    F: Copy + Fn(&'a T, &'a T) -> bool,
    G: Fn(&'a T, &'a T, &'static str) -> bool,
>(
    prior: Option<&PriorRetained<'a, T>>,
    current: &CurrentRetained<'a, T>,
    equal: F,
    same_field: G,
    reason: &str,
) -> RefusalPlan {
    let mut probe_spent = false;
    if let Some(prior) = prior {
        let held = holds_retained(prior, current.connection, current.binding, equal);
        let fields = ["revision", "epoch", "phase", "reason", "http_status"];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(fields@ =~= inspection_park_retained_fields()); }
        let same_report = same_fields(prior.marker, current.marker, &fields, same_field);
        if held && !prior.flags.inspection_confirmed {
            if !prior.flags.retry_claimed && !prior.flags.retry && same_report {
                return RefusalPlan::Replay;
            }
            probe_spent = prior.flags.probe_pending || prior.flags.probe_spent;
        }
    }
    RefusalPlan::Park {
        probe_spent,
        probe: !probe_spent
            && (reason == "deadline"
                || reason == "local_capacity_refused"
                || reason == "transport_unavailable"),
    }
}

// Rule — A repeated numbered refusal keeps its park; a new one schedules one probe for a deadline or transport failure of a new effect.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |left: &'a T, right: &'a T, field: &'static str| #[trigger] same_field.requires((left, right, field)),
        forall |left: &'a T, right: &'a T, field: &'static str, yes: bool| !(#[trigger] same_field.ensures((left, right, field), yes) && same_field.ensures((left, right, field), !yes)),
    ensures inspection_park_numbered_refusal_rule(prior, current, same_field, reason, result),
))]
pub fn numbered_refusal<'a, T, G: Copy + Fn(&'a T, &'a T, &'static str) -> bool>(
    prior: Option<&PriorNumbered<'a, T>>,
    current: &'a T,
    same_field: G,
    reason: &str,
) -> RefusalPlan {
    let mut probe_spent = false;
    if let Some(prior) = prior {
        let report = [
            "revision",
            "epoch",
            "operation",
            "fence",
            "originating_fence",
            "binding",
            "phase",
            "reason",
            "http_status",
        ];
        let effect = ["operation", "originating_fence", "binding"];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(report@ =~= inspection_park_report_fields());
            assert(effect@ =~= inspection_park_effect_fields());
        }
        let same_report = same_fields(prior.marker, current, &report, same_field);
        let same_effect = same_fields(prior.marker, current, &effect, same_field);
        if !prior.flags.retry_claimed && same_report {
            return RefusalPlan::Replay;
        }
        probe_spent = same_effect && (prior.flags.probe_pending || prior.flags.probe_spent);
    }
    RefusalPlan::Park {
        probe_spent,
        probe: !probe_spent && (reason == "deadline" || reason == "transport_unavailable"),
    }
}

// Rule — An enabled claim compares only a numbered park on a row that stores an operation envelope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_park_claim_read_rule(enabled, marker, envelope, operation, result)))]
pub fn claim_reads_park(
    enabled: bool,
    marker: bool,
    envelope: bool,
    operation: ParkText<'_>,
) -> bool {
    enabled && marker && envelope && matches!(operation, ParkText::Text(_))
}

// Rule — A marker belongs to the incumbent operation, and the successor continues that same operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        forall |left: &'a T, right: &'a T, yes: bool| !(#[trigger] equal.ensures((left, right), yes) && equal.ensures((left, right), !yes)),
    ensures inspection_park_claimed_rule(marker, binding, equal, incumbent, successor, result),
))]
pub fn claim_continues<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    marker: &ClaimMarker<'_>,
    binding: &ParkPair<'a, T>,
    equal: F,
    incumbent: &ActiveOpLease,
    successor: &ActiveOpLease,
) -> bool {
    let same_binding = same_stored(binding, equal);
    let (held, next) = (incumbent.observe(), successor.observe());
    let fence = match marker.fence {
        Some(value) => value >= 0 && value as u64 == held.fence,
        None => false,
    };
    let origin = match marker.originating_fence {
        Some(value) => value >= 0 && value as u64 == held.origin,
        None => false,
    };
    matches!(marker.version, Some(1))
        && !matches!(marker.inspection_confirmed, Some(true))
        && marker.id_present
        && marker.operation == Some(held.id)
        && fence
        && origin
        && next.id == held.id
        && next.kind as u8 == held.kind as u8
        && next.origin == held.origin
        && next.deadline_ms == held.deadline_ms
        && next.fence >= held.fence
        && same_binding
}

// Rule — A continued claim with a newer fence consumes the retry or a due probe; cleanup under the same fence stays held.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        forall |left: &'a T, right: &'a T, yes: bool| !(#[trigger] equal.ensures((left, right), yes) && equal.ensures((left, right), !yes)),
    ensures inspection_park_claim_rule(marker, binding, equal, incumbent, successor, result),
))]
pub fn claim_plan<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    marker: &ClaimMarker<'_>,
    binding: &ParkPair<'a, T>,
    equal: F,
    incumbent: &ActiveOpLease,
    successor: &ActiveOpLease,
) -> ClaimPlan {
    if !claim_continues(marker, binding, equal, incumbent, successor) {
        return ClaimPlan::Proceed;
    }
    let held = incumbent.observe();
    if successor.observe().fence == held.fence {
        return if matches!(held.kind, MajorOpKind::StopAgent | MajorOpKind::DeleteAgent) {
            ClaimPlan::Hold
        } else {
            ClaimPlan::Proceed
        };
    }
    if matches!(marker.retry, Some(true)) {
        return ClaimPlan::Retry;
    }
    match marker.probe_at_ms {
        Some(at_ms) => ClaimPlan::Probe { at_ms },
        None => ClaimPlan::Hold,
    }
}

// Rule — Only the owner instance that holds this Agent's named operation may record its park.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_park_owner_rule(claimed, owner_agent, instance, lease, result)))]
pub fn owner_holds_operation(
    claimed: &str,
    owner_agent: &str,
    instance: &str,
    lease: &ActiveOpLease,
) -> bool {
    let held = lease.observe();
    owner_agent == claimed && held.owner == instance && held.id != "" && held.fence != 0
}

/// The exact stored types and values that keep a park active in a query.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct HoldQuery {
    pub version: i64,
    pub text_type: &'static str,
    pub document_type: &'static str,
    pub fence_type: &'static str,
    pub lease_fields: i32,
    pub lease_fence_types: [&'static str; 2],
    pub absent_lease_types: [&'static str; 2],
    pub no_fence: i64,
    pub released_by: [&'static str; 2],
    pub probe_type: &'static str,
    pub server_time: &'static str,
}

// Rule — A query holds only version 1 with exact field types, no retry or confirmation, and no due probe.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_park_hold_query_rule(result)))]
pub fn hold_query() -> HoldQuery {
    HoldQuery {
        version: 1,
        text_type: "string",
        document_type: "object",
        fence_type: "long",
        lease_fields: 1,
        lease_fence_types: ["int", "long"],
        absent_lease_types: ["missing", "null"],
        no_fence: 0,
        released_by: ["retry", "inspection_confirmed"],
        probe_type: "date",
        server_time: "$$NOW",
    }
}

// Rule — A probe is due only when the server time is known and has reached it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_park_probe_rule(at_ms, now_ms, result)))]
pub fn probe_due(at_ms: i64, now_ms: Option<i64>) -> bool {
    match now_ms {
        Some(now_ms) => at_ms <= now_ms,
        None => false,
    }
}

/// The receiver owner that is executing now.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ConfirmOwner<'a> {
    pub agent: &'a str,
    pub instance: &'a str,
}

/// The conditions of a confirmation read that depend on the operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfirmQuery {
    pub before_deadline: bool,
    pub origin_stored: bool,
}

/// The stored proof of the claim that is being confirmed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum StoredProof {
    Null,
    Document { id: bool, binding: bool },
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmPlan {
    Settled,
    Confirm,
    Conflict,
}

/// The stored park beside the claim proof that names it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ConfirmMarker<'a> {
    pub proof_id: &'a str,
    pub id: Option<&'a str>,
    pub retry_claimed: Option<bool>,
    pub operation: Option<&'a str>,
    pub fence: Option<i64>,
    pub originating_fence: Option<i64>,
    pub inspection_confirmed: Option<bool>,
}

// Rule — Only the executing owner of this Agent confirms a named operation whose original fence is at most its current fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_confirm_owner_rule(claimed, owner, lease, result)))]
pub fn confirmation_admitted(
    claimed: &str,
    owner: Option<&ConfirmOwner<'_>>,
    lease: &ActiveOpLease,
) -> bool {
    let held = lease.observe();
    let owned = match owner {
        Some(owner) => owner.agent == claimed && owner.instance == held.owner,
        None => false,
    };
    owned && held.id != "" && held.origin != 0 && held.origin <= held.fence
}

// Rule — Stop and Delete may confirm after their deadline; an original fence is stored only when it differs from the current one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_confirm_query_rule(lease, result)))]
pub fn confirmation_query(lease: &ActiveOpLease) -> ConfirmQuery {
    let held = lease.observe();
    ConfirmQuery {
        before_deadline: !matches!(held.kind, MajorOpKind::StopAgent | MajorOpKind::DeleteAgent),
        origin_stored: held.origin != held.fence,
    }
}

// Rule — A null proof means that this claim consumed no retry; only a complete proof beside a stored park is compared.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_confirm_proof_rule(proof, marker, result)))]
pub fn confirmation_proof(proof: StoredProof, marker: bool) -> ConfirmPlan {
    match proof {
        StoredProof::Null => ConfirmPlan::Settled,
        StoredProof::Document {
            id: true,
            binding: true,
        } if marker => ConfirmPlan::Confirm,
        _ => ConfirmPlan::Conflict,
    }
}

// Rule — Confirm only the consumed park that this claim's proof names; an already confirmed one is settled.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        forall |left: &'a R, right: &'a R| #[trigger] equal_runtime.requires((left, right)),
        forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        forall |left: &'a R, right: &'a R, yes: bool| !(#[trigger] equal_runtime.ensures((left, right), yes) && equal_runtime.ensures((left, right), !yes)),
        forall |left: &'a T, right: &'a T, yes: bool| !(#[trigger] equal.ensures((left, right), yes) && equal.ensures((left, right), !yes)),
    ensures inspection_confirm_marker_rule(marker, lease, runtime, equal_runtime, binding, equal, result),
))]
pub fn confirmation_plan<'a, R, T, E: Fn(&'a R, &'a R) -> bool, F: Fn(&'a T, &'a T) -> bool>(
    marker: &ConfirmMarker<'_>,
    lease: &ActiveOpLease,
    // The proved binding beside the runtime that answered.
    runtime: &ParkPair<'a, R>,
    equal_runtime: E,
    // The binding stored in the park beside the one stored in its proof.
    binding: &ParkPair<'a, T>,
    equal: F,
) -> ConfirmPlan {
    let same_runtime = same_stored(runtime, equal_runtime);
    let same_binding = same_stored(binding, equal);
    let held = lease.observe();
    let fence = match marker.fence {
        Some(value) => value >= 0 && value as u64 == held.fence,
        None => false,
    };
    let origin = match marker.originating_fence {
        Some(value) => value >= 0 && value as u64 == held.origin,
        None => false,
    };
    if !(same_runtime
        && marker.id == Some(marker.proof_id)
        && same_binding
        && matches!(marker.retry_claimed, Some(true))
        && marker.operation == Some(held.id)
        && fence
        && origin)
    {
        return ConfirmPlan::Conflict;
    }
    if matches!(marker.inspection_confirmed, Some(true)) {
        ConfirmPlan::Settled
    } else {
        ConfirmPlan::Confirm
    }
}
