//! Decisions on the original ACP envelope, retained output and prompt identity.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_evidence_spec.rs");

// Rule — Bind every complete response to this exact live challenge, session, protocol and configuration.
#[cfg_attr(verus_keep_ghost,verus_spec(result => ensures completion_envelope_rule(complete, version, session, expected, challenge, sent, digest, target, generation,result)))]
pub fn completion_envelope(
    complete: bool,
    version: u64,
    session: &str,
    expected: &str,
    challenge: &str,
    sent: &str,
    digest: &str,
    target: &str,
    generation: u64,
) -> bool {
    complete
        && version == 1
        && session == expected
        && challenge == sent
        && digest == target
        && generation <= 9_007_199_254_740_991
}

// Rule — A second read must attest the same provider incarnation and generation. Each read has a fresh challenge.
#[cfg_attr(verus_keep_ghost,verus_spec(result => ensures completion_owner_rule(old, next,result)))]
pub fn completion_owner(
    old: (&str, &str, &str, &str, u64),
    next: (&str, &str, &str, &str, u64),
) -> bool {
    old.0 == next.0 && old.1 == next.1 && old.2 == next.2 && old.3 == next.3 && old.4 == next.4
}

// Rule — Only the exact challenge and first supported response version may supply up to 32 sessions.
#[cfg_attr(verus_keep_ghost,verus_spec(result => ensures current_scope_rule(version, challenge, sent, count,result)))]
pub fn current_scope(version: u64, challenge: &str, sent: &str, count: usize) -> bool {
    version == 1 && challenge == sent && count <= 32
}

// Rule — Require a nonempty session of at most 256 UTF-8 bytes and the fixed binding width.
#[cfg_attr(verus_keep_ghost,verus_spec(result => ensures current_width_rule(bytes, digest,result)))]
pub fn current_width(bytes: usize, digest: usize) -> bool {
    bytes != 0 && bytes <= 256 && digest == 67
}

// Rule — Only nonnumeric nodes at depth zero through 64 enter the canonical writer.
#[cfg_attr(verus_keep_ghost,verus_spec(result => ensures digest_depth_rule(depth, numeric,result)))]
pub fn digest_depth(depth: usize, numeric: bool) -> bool {
    depth <= 64 && !numeric
}

// Rule — Canonical configuration accepts exactly the first 64 KiB, without wrapping the byte counter.
#[cfg_attr(verus_keep_ghost,verus_spec(result => ensures digest_room_rule(consumed, extra,result)))]
pub fn digest_room(consumed: usize, extra: usize) -> bool {
    consumed <= 65_536 && extra <= 65_536 - consumed
}

// Rule — Once a retained cursor is observed, accept exactly its nonzero successor on the same stream.
#[cfg_attr(verus_keep_ghost,verus_spec(result => ensures output_continuity_rule(expected, observed, previous, cursor,result)))]
pub fn output_continuity(
    expected: u128,
    observed: u128,
    previous: Option<u64>,
    cursor: u64,
) -> bool {
    if expected != observed || cursor == 0 {
        return false;
    }
    match previous {
        None => true,
        Some(last) => cursor - 1 == last,
    }
}

// Rule — Advance the local durable cursor only after successful transport and only for a strictly larger acknowledgement.
#[cfg_attr(verus_keep_ghost,verus_spec(result => ensures acknowledged_cursor_rule(published, receipt,result)))]
pub fn acknowledged_cursor(published: u64, receipt: u64) -> bool {
    receipt > published
}

// Rule — Retained startup queues consume at most their configured frame budget.
#[cfg_attr(verus_keep_ghost,verus_spec(result => ensures output_startup_rule(used, incoming, budget,result)))]
pub fn output_startup(used: usize, incoming: usize, budget: usize) -> bool {
    used.saturating_add(incoming) <= budget
}

// Rule — Only the exact active request can release its local waiter.
#[cfg_attr(verus_keep_ghost,verus_spec(result => ensures active_prompt_rule(active, observed,result)))]
pub fn active_prompt(active: Option<&str>, observed: &str) -> bool {
    match active {
        None => false,
        Some(id) => id == observed,
    }
}

// Rule — Only an idle context with a positive sequence may consult a managed binding.
#[cfg_attr(verus_keep_ghost,verus_spec(result => ensures permission_transport_rule(sequence, busy,result)))]
pub fn permission_transport(sequence: u64, busy: bool) -> bool {
    sequence != 0 && !busy
}

// Rule — Only a method-not-found response permits repeating an attempted native resume as a load.
#[cfg_attr(verus_keep_ghost,verus_spec(result => ensures retained_restore_rule(code,result)))]
pub fn retained_restore(code: Option<i64>) -> bool {
    code == Some(-32601)
}

// Rule — An absent optional reply identity is allowed. A present one must be text matching the original session.
#[cfg_attr(verus_keep_ghost,verus_spec(result => ensures session_reply_rule(expected, observed,result)))]
pub fn session_reply(expected: &str, observed: Option<Option<&str>>) -> bool {
    match observed {
        None => true,
        Some(Some(id)) => id == expected,
        Some(None) => false,
    }
}

// Rule — Keep explicit prompt identity on exactly scoped outcomes, even when general prompt evidence is disabled.
#[cfg_attr(verus_keep_ghost,verus_spec(result => ensures turn_scope_rule(evidence, scoped,result)))]
pub fn turn_scope(evidence: bool, scoped: bool) -> bool {
    evidence || scoped
}

// Rule — Deliver a runtime notification only to the exact active session.
#[cfg_attr(verus_keep_ghost,verus_spec(result => ensures route_session_rule(active, requested,result)))]
pub fn route_session(active: &str, requested: &str) -> bool {
    active == requested
}

// Rule — A supplied locator with no waiter is a replay, never a second live answer.
#[cfg_attr(verus_keep_ghost,verus_spec(result => ensures permission_reply_rule(locator, waiter,result)))]
pub fn permission_reply(locator: bool, waiter: bool) -> bool {
    locator && !waiter
}

// Rule — An active prompt can rejoin only with both a known stream and the original conversation.
#[cfg_attr(verus_keep_ghost,verus_spec(result => ensures prompt_restore_rule(expected, active, has_stream, requested, owner,result)))]
pub fn prompt_restore(
    expected: &str,
    active: Option<&str>,
    has_stream: bool,
    requested: Option<&str>,
    owner: &str,
) -> bool {
    match (active, requested) {
        (Some(prompt), Some(conversation)) => {
            has_stream && prompt == expected && conversation == owner
        }
        _ => false,
    }
}

// Rule — Recovered prompt state requires an explicit retained conversation.
#[cfg_attr(verus_keep_ghost,verus_spec(result => ensures resume_admission_rule(prompt, retained,result)))]
pub fn resume_admission(prompt: bool, retained: bool) -> bool {
    !prompt || retained
}

// Rule — Reject bound output custody without a retained stream identity.
#[cfg_attr(verus_keep_ghost,verus_spec(result => ensures subscription_output_rule(required, stream,result)))]
pub fn subscription_output(required: bool, stream: bool) -> bool {
    !required || stream
}

// Rule — Bounded dispatch uses control capacity for cancellation and permission replies, data for other inputs.
#[cfg_attr(verus_keep_ghost,verus_spec(result => ensures budget_class_rule(cancel, permission,result)))]
pub fn budget_class(cancel: bool, permission: bool) -> bool {
    cancel || permission
}

// Rule — The retained-output acknowledgement must name a non-nil stream in version one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_capability_rule(version, stream, result)))]
pub fn output_capability(version: u32, stream: u128) -> bool {
    version == 1 && stream != 0
}
