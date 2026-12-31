//! Which recorded failure tells that private text was kept.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("transcript_records_spec.rs");

/// The class of a failure caused by a full log.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const AGENT_LOG_CAPACITY_FAILURE: &str = "agent_log_capacity_exceeded";

// Rule — Only the exact server-owned capacity failure and private-prefix notice expose retained-output availability.
#[cfg_attr(verus_keep_ghost, verus_spec(available =>
    ensures private_prefix_notice_rule(class, detail, available),
))]
pub fn is_private_prefix_notice(class: &str, detail: &str) -> bool {
    const NOTICE: &str = "This Agent cannot continue because its conversation history is full. Some partial output could not be saved in the conversation history. It is retained privately; contact support to recover it through an operator export.";
    class == AGENT_LOG_CAPACITY_FAILURE && detail == NOTICE
}
