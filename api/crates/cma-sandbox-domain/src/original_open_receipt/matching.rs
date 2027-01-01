//! Whether a stored receipt belongs to the first conversation of an Agent.
use crate::binding::validation::valid_sha256;
use cma_types::nonblank;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("matching_spec.rs");

/// The startup that opened the conversation, with the key that its Agent, operation and fence give.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct StartupFacts<'a> {
    pub operation_id: &'a str,
    pub originating_fence: u64,
    pub conversation_id: &'a str,
    pub derived_key: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct ReceiptFacts<'a> {
    pub operation_id: &'a str,
    pub request_sha256: &'a str,
    /// The time of completion in seconds, if it can be read.
    pub completed_at: Option<u64>,
    pub startup: Option<StartupFacts<'a>>,
}

// Rule — A startup gives a receipt when its runtime has a generation and its authority is not older than the operation.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures startup_receipt_rule(authority_fence, originating_fence, runtime_generation, admitted)))]
pub fn startup_receipt_admitted(
    authority_fence: u64,
    originating_fence: u64,
    runtime_generation: u64,
) -> bool {
    authority_fence >= originating_fence && runtime_generation != 0
}

// Rule — A receipt without a startup is named `agent:`, the Agent and `:open:v1`.
#[cfg_attr(verus_keep_ghost, verus_spec(own => ensures plain_open_operation_rule(operation_id, agent_id, own)))]
pub fn is_plain_open_operation(operation_id: &str, agent_id: &str) -> bool {
    let whole = operation_id.as_bytes();
    let prefix = "agent:".as_bytes();
    let agent = agent_id.as_bytes();
    let suffix = ":open:v1".as_bytes();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(whole@ == prefix@ + agent@ + suffix@ ==> whole@.take(prefix@.len() as int) =~= prefix@);
    }
    if !whole.starts_with(prefix) {
        return false;
    }
    let rest = &whole[prefix.len()..whole.len()];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(whole@ =~= prefix@ + rest@);
        assert((prefix@ + agent@ + suffix@).skip(prefix@.len() as int) =~= agent@ + suffix@);
        assert(whole@ == prefix@ + agent@ + suffix@ <==> rest@ == agent@ + suffix@) by {
            if rest@ == agent@ + suffix@ { assert(prefix@ + rest@ =~= prefix@ + agent@ + suffix@); }
            if whole@ == prefix@ + agent@ + suffix@ { assert(rest@ =~= whole@.skip(prefix@.len() as int)); }
        }
        assert(rest@ == agent@ + suffix@ ==> rest@.take(agent@.len() as int) =~= agent@);
    }
    if !rest.starts_with(agent) {
        return false;
    }
    let end = &rest[agent.len()..rest.len()];
    let own = end.len() == suffix.len() && end.starts_with(suffix);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(rest@ =~= agent@ + end@);
        assert((agent@ + suffix@).skip(agent@.len() as int) =~= suffix@);
        assert(rest@ == agent@ + suffix@ <==> end@ == suffix@) by {
            if rest@ == agent@ + suffix@ { assert(end@ =~= rest@.skip(agent@.len() as int)); }
        }
        assert(own <==> end@ == suffix@) by {
            if own { assert(end@ =~= suffix@); }
            if end@ == suffix@ { assert(suffix@.is_prefix_of(end@)); }
        }
    }
    own
}

// Rule — A receipt has the digest of its request and a readable time. With a startup it carries the key of that startup and this conversation, without one it is named after the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures open_receipt_rule(receipt, agent_id, conversation_id, matched)))]
pub fn open_receipt_matches(
    receipt: ReceiptFacts<'_>,
    agent_id: &str,
    conversation_id: &str,
) -> bool {
    let own = match receipt.startup {
        Some(startup) => {
            startup.originating_fence > 0
                && nonblank(startup.operation_id)
                && nonblank(startup.conversation_id)
                && startup.conversation_id == conversation_id
                && startup.derived_key == receipt.operation_id
        }
        None => is_plain_open_operation(receipt.operation_id, agent_id),
    };
    valid_sha256(receipt.request_sha256) && receipt.completed_at.is_some() && own
}
