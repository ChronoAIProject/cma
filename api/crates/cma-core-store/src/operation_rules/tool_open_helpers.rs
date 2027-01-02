//! Exact optional Tool Open records and retained startup publication evidence.

use crate::agent_tool_open_identity::{tool_open_settlement, OpenSettlement};
use cma_sandbox_domain::status::WorktreeStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("tool_open_helpers_spec.rs");

// Rule — Check the actual retained subject only when present, then return precisely the qualified record.
#[cfg_attr(verus_keep_ghost, verus_spec(subject =>
    requires observed matches Some(record) ==> tool_open_subject_answer(record, qualify),
    ensures tool_open_subject_rule(observed, qualify, subject)
))]
pub fn tool_open_subject<'a, A, F: FnOnce(&'a A) -> bool>(
    observed: Option<&'a A>,
    qualify: F,
) -> Option<&'a A> {
    let Some(record) = observed else {
        return None;
    };
    if qualify(record) {
        Some(record)
    } else {
        None
    }
}

// Rule — Options can be constructed only from the original Agent and Worktree pair.
#[cfg_attr(verus_keep_ghost, verus_spec(pair => ensures tool_open_parent_pair_rule(agent, tree, pair)))]
pub fn tool_open_parent_pair<'a, A, T>(
    agent: Option<&'a A>,
    tree: Option<&'a T>,
) -> Option<(&'a A, &'a T)> {
    match (agent, tree) {
        (Some(agent), Some(tree)) => Some((agent, tree)),
        _ => None,
    }
}

// Rule — A lineage validation error refuses the original Tool Open.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures tool_open_lineage_rule(observed, valid)))]
pub fn tool_open_lineage<E>(observed: Result<(), E>) -> bool {
    observed.is_ok()
}

// Rule — Retain the decoded record. Missing or malformed legacy documents cannot supply evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(decoded => ensures tool_open_decoded_rule(observed, decoded)))]
pub fn tool_open_decoded<T, E>(observed: Result<T, E>) -> Option<T> {
    match observed {
        Ok(record) => Some(record),
        Err(_) => None,
    }
}

// Rule — A settled attachment must have a Ready Worktree and the exact present retained conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures tool_open_settled_entry_rule(tree, expected, observed, valid)))]
pub fn tool_open_settled_entry(
    tree: WorktreeStatus,
    expected: Option<&str>,
    observed: Option<&str>,
) -> bool {
    matches!(tree, WorktreeStatus::Ready)
        && matches!((expected, observed), (Some(expected), Some(observed)) if expected == observed)
}

// Rule — Read settlement only from the current persisted writer.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures tool_open_witness_fence_rule(expected, observed, current)))]
pub fn tool_open_witness_fence(expected: u64, observed: Option<u64>) -> bool {
    observed == Some(expected)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SettledOpenRoute<'a, S> {
    Refuse,
    Restart(&'a S),
    Startup,
}

// Rule — Restart requires its settlement; startup requires no active operation fields.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures tool_open_settled_route_rule(kind, operation_present, kind_present, settlement, route)))]
pub fn tool_open_settled_route<'a, S>(
    kind: Option<&str>,
    operation_present: bool,
    kind_present: bool,
    settlement: Option<&'a S>,
) -> SettledOpenRoute<'a, S> {
    if matches!(kind, Some(kind) if kind == "restart_agent") {
        return match settlement {
            Some(settlement) => SettledOpenRoute::Restart(settlement),
            None => SettledOpenRoute::Refuse,
        };
    }
    if operation_present || kind_present {
        SettledOpenRoute::Refuse
    } else {
        SettledOpenRoute::Startup
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OpenStartupExpected<'a, P> {
    pub operation: &'a str,
    pub revision: u64,
    pub created_at: &'a str,
    pub originating_fence: u64,
    pub write_fence: u64,
    pub request_digest: &'a str,
    pub effect_id: &'a str,
    pub agent: &'a str,
    pub conversation: Option<&'a str>,
    pub generation: Option<u64>,
    pub path: &'a str,
    pub branch: &'a str,
    pub base_commit: &'a str,
    pub provenance: &'a P,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OpenStartupWitness<'a, P> {
    pub settlement: Option<OpenSettlement<'a>>,
    pub originating_fence: Option<u64>,
    pub request_digest: Option<&'a str>,
    pub created_at: Option<&'a str>,
    pub provenance: Option<&'a P>,
    pub agent: &'a str,
    pub effect_id: &'a str,
    pub derived_effect: &'a str,
    pub proof_digest: &'a str,
    pub write_fence: u64,
    pub conversation: &'a str,
    pub generation: u64,
    pub path: &'a str,
    pub branch: &'a str,
    pub base_commit: &'a str,
}

// Rule — Confirm every coordinate of the retained original startup Ready proof, including optional settlement.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    requires witness.provenance matches Some(stored) ==> tool_open_provenance_answer(stored, expected.provenance, same),
    ensures tool_open_startup_witness_rule(expected, witness, same, valid)
))]
pub fn tool_open_startup_witness<'a, P, F: FnOnce(&'a P, &'a P) -> bool>(
    expected: &OpenStartupExpected<'a, P>,
    witness: &OpenStartupWitness<'a, P>,
    same: F,
) -> bool {
    if expected.operation.is_empty() {
        return false;
    }
    let settlement_matches = match witness.settlement {
        None => true,
        Some(settled) => tool_open_settlement(
            settled,
            expected.operation,
            expected.write_fence,
            expected.revision,
        ),
    };
    if !settlement_matches {
        return false;
    }
    witness.originating_fence == Some(expected.originating_fence)
        && matches!(witness.request_digest, Some(digest) if digest == expected.request_digest)
        && matches!(witness.created_at, Some(created) if created == expected.created_at)
        && tool_open_provenance(witness.provenance, expected.provenance, same)
        && witness.agent == expected.agent
        && witness.effect_id == expected.effect_id
        && witness.derived_effect == expected.effect_id
        && witness.proof_digest == expected.request_digest
        && witness.write_fence == expected.write_fence
        && matches!(expected.conversation, Some(conversation) if conversation == witness.conversation)
        && expected.generation == Some(witness.generation)
        && witness.path == expected.path
        && witness.branch == expected.branch
        && witness.base_commit == expected.base_commit
}

// Rule — A decoded witness must carry the exact recorded provenance.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    requires observed matches Some(stored) ==> tool_open_provenance_answer(stored, expected, same),
    ensures tool_open_provenance_rule(observed, expected, same, valid)
))]
pub fn tool_open_provenance<'a, P, F: FnOnce(&'a P, &'a P) -> bool>(
    observed: Option<&'a P>,
    expected: &'a P,
    same: F,
) -> bool {
    match observed {
        Some(stored) => same(stored, expected),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OpenRestartDispatch<'a> {
    pub fence: u64,
    pub effect: &'a str,
    pub digest: &'a str,
}

// Rule — Check the original dispatch authority before hashing its stored payload.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures tool_open_restart_dispatch_rule(tree, expected, observed, derived, valid)))]
pub fn tool_open_restart_dispatch(
    tree: WorktreeStatus,
    expected: OpenRestartDispatch<'_>,
    observed: OpenRestartDispatch<'_>,
    derived: &str,
) -> bool {
    matches!(tree, WorktreeStatus::Ready)
        && observed.fence == expected.fence
        && observed.effect == expected.effect
        && derived == expected.effect
        && observed.digest == expected.digest
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OpenRestartAttachment<'a> {
    pub digest: &'a str,
    pub agent: &'a str,
    pub conversation: Option<&'a str>,
    pub live_conversation: Option<&'a str>,
    pub operation: &'a str,
    pub resume: Option<&'a str>,
}

// Rule — A validated dispatch must still name the original Agent, conversation, and attachment.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures tool_open_restart_attachment_rule(digest, agent, conversation, effect, observed, valid)))]
pub fn tool_open_restart_attachment(
    digest: &str,
    agent: &str,
    conversation: Option<&str>,
    effect: &str,
    observed: OpenRestartAttachment<'_>,
) -> bool {
    observed.digest == digest
        && observed.agent == agent
        && tool_open_optional_text(observed.conversation, conversation)
        && tool_open_optional_text(observed.live_conversation, conversation)
        && observed.operation == effect
        && tool_open_optional_text(observed.resume, conversation)
}

// Rule — Optional conversation identities agree only at identical presence and text.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures tool_open_optional_text_rule(left, right, valid)))]
pub fn tool_open_optional_text(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left == right,
        (None, None) => true,
        _ => false,
    }
}

// Rule — Only a Restart finality record may supply retained Restart provenance.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures tool_open_restart_witness_tag_rule(observed, valid)))]
pub fn tool_open_restart_witness_tag(observed: Option<&str>) -> bool {
    matches!(observed, Some(kind) if kind == "restart")
}
