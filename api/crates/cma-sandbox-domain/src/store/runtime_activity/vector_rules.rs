#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("vector_rules_spec.rs");

/// Row identifiers may contain whitespace but must be nonempty and free of controls.
#[allow(
    clippy::needless_as_bytes,
    reason = "Use the UTF-8 byte length in the proof"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_row_rule(id, revision, result)))]
pub fn activity_row_identity_valid(id: &str, revision: Option<u64>) -> bool {
    !id.is_empty()
        && id.as_bytes().len() <= 512
        && id.chars().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == row_scalar_allowed(scalar)))]
            |scalar: char| {
                // Unicode Cc has the stable ranges used by Rust core::char::is_control.
                let code = scalar as u32;
                code >= 32 && (code < 127 || code > 159)
            },
        )
        && !matches!(revision, Some(0))
}

/// The Sandbox's own row must carry its ID and both version stamps.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_sandbox_row_rule(sandbox, recorded, revision, sequence, result)))]
pub fn activity_sandbox_row_matches(
    sandbox: &str,
    recorded: &str,
    revision: Option<u64>,
    sequence: Option<u64>,
) -> bool {
    sandbox == recorded && revision.is_some() && sequence.is_some()
}

/// A command lane or log row must belong to an Agent in the same observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_agent_member_rule(agents, id, result)))]
pub fn activity_agent_member(agents: &[&str], id: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= agents.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] agents@[i])@ != id@,
        decreases agents.len() - index,
    ))]
    while index < agents.len() {
        if agents[index] == id {
            return true;
        }
        index += 1;
    }
    false
}

/// The Agent's log has at most one matching head or tail. Zero may omit it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_log_rule(revision, sequence, rows, first, result)))]
pub fn activity_log_matches(
    revision: Option<u64>,
    sequence: Option<u64>,
    rows: usize,
    first: Option<Option<u64>>,
) -> bool {
    if revision.is_none() {
        return false;
    }
    match (sequence, rows, first) {
        (Some(0), 0, None) => true,
        (Some(expected), 1, Some(Some(actual))) => expected == actual,
        _ => false,
    }
}
