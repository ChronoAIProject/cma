//! Confirm a historical Agent startup purge using its original retained evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("purge_confirmation_spec.rs");

/// The exact operation and Agent counters read before checking the receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PurgeHeader<'a> {
    pub operation: &'a str,
    pub observation_generation: u64,
    pub agent_revision: u64,
    pub authority: u64,
    pub agent_fence: u64,
    pub originating_fence: u64,
}

/// Rule — The nested settled operation and the original Agent fencing bounds
/// must match before reading the remaining reservation fields.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    requires purge_pair_answers(observed, settled, same),
    ensures purge_header_result(observed, settled, &header, same, valid),
))]
pub fn purge_header_matches<'a, D, Same: FnOnce(&'a D, &'a D) -> bool>(
    observed: &'a D,
    settled: &'a D,
    header: PurgeHeader<'_>,
    same: Same,
) -> bool {
    same(observed, settled)
        && !header.operation.is_empty()
        && header.observation_generation > 0
        && header.observation_generation <= header.agent_revision
        && Some(header.authority) == header.agent_fence.checked_add(1)
        && header.originating_fence > 0
        && header.originating_fence <= header.agent_fence
}

/// The original signed reservation fence and the retained receiver identity.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PurgeOrigin<'a> {
    pub stored_fence: i64,
    pub signed_fence: i64,
    pub receiver_sandbox: &'a str,
    pub agent_sandbox: &'a str,
    pub receiver_workspace: Option<&'a str>,
    pub agent_workspace: &'a str,
    pub home: &'a str,
    pub boot: &'a str,
}

/// Rule — The reservation must name the original receiver, Sandbox and
/// Workspace, and preserve its nonempty Home and boot identities.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures purge_origin_result(&origin, valid)))]
pub fn purge_origin_matches(origin: PurgeOrigin<'_>) -> bool {
    origin.stored_fence == origin.signed_fence
        && origin.receiver_sandbox == origin.agent_sandbox
        && match origin.receiver_workspace {
            Some(workspace) => workspace == origin.agent_workspace,
            None => false,
        }
        && !origin.home.is_empty()
        && !origin.boot.is_empty()
}

/// Rule — The read-back purge boot must be the receiver's original boot, and
/// the reserved runtime must be identified before reading its observed ID.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures purge_boot_result(observed, expected, runtime, valid)))]
pub fn purge_boot_matches(observed: &str, expected: &str, runtime: &str) -> bool {
    observed == expected && !runtime.is_empty()
}

/// Rule — The actual purge runtime ID must match the original reservation;
/// only a positive retained generation permits reading the observed generation.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures purge_runtime_result(observed, expected, generation, valid)))]
pub fn purge_runtime_matches(observed: &str, expected: &str, generation: u64) -> bool {
    observed == expected && generation > 0
}

/// Rule — The original checked signed generation must match the read-back
/// generation, with a positive reserved receiver epoch before its observed read.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures purge_generation_result(observed, expected, epoch, valid)))]
pub fn purge_generation_matches(observed: i64, expected: i64, epoch: i64) -> bool {
    observed == expected && epoch > 0
}

/// One original field read in the remaining purge authority and finality chain.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PurgeField<'a> {
    OwnerEpoch {
        observed: i64,
        expected: i64,
    },
    OwnerMember(&'a str),
    ActionKey {
        observed: &'a str,
        expected: &'a str,
    },
    AuthorityFence {
        observed: i64,
        expected: i64,
    },
    Kind(&'a str),
    Slot {
        observed: &'a str,
        expected: &'a str,
    },
    SurvivingProcesses(i64),
}

/// Rule — Check exactly the reached original numbered purge authority or finality
/// field before asking the caller to read the next field.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures purge_field_result(field, valid)))]
pub fn purge_field_matches(field: PurgeField<'_>) -> bool {
    match field {
        PurgeField::OwnerEpoch { observed, expected } => observed == expected,
        PurgeField::OwnerMember(member) => !member.is_empty(),
        PurgeField::ActionKey { observed, expected } => observed == expected,
        PurgeField::AuthorityFence { observed, expected } => observed == expected,
        PurgeField::Kind(kind) => kind == "agent_slot",
        PurgeField::Slot { observed, expected } => observed == expected,
        PurgeField::SurvivingProcesses(count) => count == 0,
    }
}

/// The original Agent log row plus its actual expected transition kind.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PurgeLog<'a, Kind> {
    pub agent: &'a str,
    pub expected_agent: &'a str,
    pub sequence: u64,
    pub last_sequence: u64,
    pub kind: &'a Kind,
    pub expected_kind: &'a Kind,
}

/// Rule — Only this Agent's positive, retained log position and exact
/// original Starting-to-Failed transition can confirm the purge.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    requires purge_log_answers(log, same),
    ensures purge_log_result(log, same, valid),
))]
pub fn purge_log_matches<'a, K, Same: FnOnce(&'a K, &'a K) -> bool>(
    log: &PurgeLog<'a, K>,
    same: Same,
) -> bool {
    log.agent == log.expected_agent
        && log.sequence > 0
        && log.sequence <= log.last_sequence
        && same(log.kind, log.expected_kind)
}

/// Borrow this actual Sandbox event and the original Agent identity.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PurgeEvent<'a, Kind, Agent> {
    pub sandbox: &'a str,
    pub expected_sandbox: &'a str,
    pub sequence: u64,
    pub kind: &'a Kind,
    pub agent: &'a Agent,
}

/// Rule — The actual positive Sandbox event must be the original Agent's
/// Starting-to-Failed event, checked only after its Sandbox and position.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    requires purge_event_answers(event, matches_kind),
    ensures purge_event_result(event, matches_kind, valid),
))]
pub fn purge_event_matches<'a, K, A, Match: FnOnce(&'a K, &'a A) -> bool>(
    event: &PurgeEvent<'a, K, A>,
    matches_kind: Match,
) -> bool {
    event.sandbox == event.expected_sandbox
        && event.sequence > 0
        && matches_kind(event.kind, event.agent)
}

/// Rule — The original command must report the exact unavailable code, and
/// both retained times must equal the original failure time. Return that
/// original owned time only when all three agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires purge_pair_answers(code, expected_code, same),
    ensures purge_failure_time_result(code, expected_code, same, &failure_at, log_at, event_at, result),
))]
pub fn purge_failure_time<'a, C, Same: FnOnce(&'a C, &'a C) -> bool>(
    code: &'a C,
    expected_code: &'a C,
    same: Same,
    failure_at: String,
    log_at: &str,
    event_at: &str,
) -> Option<String> {
    if same(code, expected_code) && log_at == failure_at.as_str() && event_at == failure_at.as_str()
    {
        Some(failure_at)
    } else {
        None
    }
}
