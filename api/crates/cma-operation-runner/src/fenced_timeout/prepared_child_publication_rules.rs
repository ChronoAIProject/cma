//! Carry the Prepared Agent attachment from the original receiver evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_child_publication_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedAttachment<'a, S> {
    pub runtime: &'a str,
    pub generation: i64,
    pub boot: &'a str,
    pub operation: &'a str,
    pub authority: i64,
    pub conversation: &'a str,
    pub stream: &'a S,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedAttachmentInput<'a, S> {
    pub runtime: &'a str,
    pub bound_generation: Option<u64>,
    pub boot: Option<&'a str>,
    pub operation: &'a str,
    pub authority: u64,
    pub conversation: &'a str,
    pub stream: &'a S,
}

/// Carry the original attachment evidence after exactly the existing generation
/// and signed BSON width checks. The receiver has separately qualified identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures prepared_attachment_result(runtime, generation, result),
))]
pub fn prepared_attachment<'a, S>(
    runtime: Option<PreparedAttachmentInput<'a, S>>,
    generation: Option<u64>,
) -> Option<PreparedAttachment<'a, S>> {
    let runtime = runtime?;
    let generation = generation?;
    if generation == 0 || !matches!(runtime.bound_generation, Some(bound) if bound == generation) {
        return None;
    }
    let boot = runtime.boot?;
    if generation > i64::MAX as u64 || runtime.authority > i64::MAX as u64 {
        return None;
    }
    Some(PreparedAttachment {
        runtime: runtime.runtime,
        generation: generation as i64,
        boot,
        operation: runtime.operation,
        authority: runtime.authority as i64,
        conversation: runtime.conversation,
        stream: runtime.stream,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreparedAgentProfile<'a, P> {
    Snapshot {
        admitted: &'a P,
        retained: &'a P,
    },
    Digest {
        recorded: &'a str,
        computed: &'a str,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PreparedAgentProfileStep {
    ReadAgent,
    CheckDigest,
    Conflict,
    Corrupt,
}

/// The exact pinned profile admits the Agent reader. A replacement must
/// classify its own digest before the caller reports Conflict or Corrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    requires prepared_agent_profile_one_answer(observed, same),
    ensures prepared_agent_profile_result(observed, same, step),
))]
pub fn prepared_agent_profile<'a, P, F: FnOnce(&'a P, &'a P) -> bool>(
    observed: PreparedAgentProfile<'a, P>,
    same: F,
) -> PreparedAgentProfileStep {
    use PreparedAgentProfileStep::{CheckDigest, Conflict, Corrupt, ReadAgent};

    match observed {
        PreparedAgentProfile::Snapshot { admitted, retained } => {
            if same(admitted, retained) {
                ReadAgent
            } else {
                CheckDigest
            }
        }
        PreparedAgentProfile::Digest { recorded, computed } => {
            if recorded == computed {
                Conflict
            } else {
                Corrupt
            }
        }
    }
}
