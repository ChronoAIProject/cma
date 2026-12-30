//! Check the retained revision and Sandbox identity in a mutation request.

use super::state_rules::channel_timestamp_order;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("mutation_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ChannelMutationEvidence<'a> {
    pub expected_revision: u64,
    pub agent_created_at: Option<u64>,
    pub occurred_at: Option<u64>,
    pub creation_sandbox: &'a str,
    pub creation_sandbox_time: &'a str,
    pub fence_sandbox: &'a str,
    pub fence_sandbox_time: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_mutation_evidence_rule(evidence, result)))]
pub fn channel_mutation_evidence(evidence: ChannelMutationEvidence<'_>) -> bool {
    evidence.expected_revision < i64::MAX as u64
        && channel_timestamp_order(evidence.agent_created_at, evidence.occurred_at)
        && evidence.creation_sandbox == evidence.fence_sandbox
        && evidence.creation_sandbox_time == evidence.fence_sandbox_time
}
