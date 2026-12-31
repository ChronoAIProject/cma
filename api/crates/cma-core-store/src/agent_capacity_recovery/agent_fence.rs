//! Exact BSON filter for a captured capacity recovery Agent.

use cma_kit_mongo::signed;
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::bson::{doc, Document};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_fence_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RecoveryAgentFence<'a> {
    pub id: (&'static str, &'a str),
    pub owner: (&'static str, &'a str),
    pub sandbox: (&'static str, &'a str),
    pub revision: (&'static str, i64),
    pub last_sequence: (&'static str, i64),
    pub envelope_fields: [&'static str; 4],
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures recovery_agent_fence_rule(id, owner, sandbox, revision, last_sequence, plan)))]
pub fn recovery_agent_fence_plan<'a>(
    id: &'a str,
    owner: &'a str,
    sandbox: &'a str,
    revision: i64,
    last_sequence: i64,
) -> RecoveryAgentFence<'a> {
    RecoveryAgentFence {
        id: ("_id", id),
        owner: ("owner", owner),
        sandbox: ("sandbox_id", sandbox),
        revision: ("revision", revision),
        last_sequence: ("last_seq", last_sequence),
        envelope_fields: [
            "document_schema_version",
            "agent_log_format",
            "agent_log_incarnation",
            "agent_log_head_revision",
        ],
    }
}

// formal: core — Render the exact Agent fence with the original envelope constraints. | agent_capacity_recovery::agent_fence::recovery_agent_fence_plan
pub fn recovery_agent_fence_filter(
    id: &str,
    owner: &str,
    sandbox: &str,
    revision: i64,
    last_sequence: i64,
    row: &Document,
) -> Document {
    let plan = recovery_agent_fence_plan(id, owner, sandbox, revision, last_sequence);
    let mut filter = doc! {
        (plan.id.0): plan.id.1,
        (plan.owner.0): plan.owner.1,
        (plan.sandbox.0): plan.sandbox.1,
        (plan.revision.0): plan.revision.1,
        (plan.last_sequence.0): plan.last_sequence.1,
    };
    for key in plan.envelope_fields {
        match row.get(key) {
            Some(value) => {
                filter.insert(key, value.clone());
            }
            None => {
                filter.insert(key, doc! {"$exists": false});
            }
        }
    }
    filter
}

/// Fence one Agent row that the caller has already read as exactly this Agent.
// formal: core — Render the fence with the original revision and head of the read Agent. | BSON and Layer 2 Agent | Convert both counts with their own error text. | agent_capacity_recovery::agent_fence::recovery_agent_fence_plan
pub fn agent_envelope_filter(agent: &Agent, row: &Document) -> Result<Document, SandboxStoreError> {
    let number = |value, name| signed(value, name).map_err(SandboxStoreError::Corrupt);
    Ok(recovery_agent_fence_filter(
        agent.id.as_str(),
        agent.owner.as_str(),
        agent.sandbox_id.as_str(),
        number(agent.revision, "recovery Agent revision")?,
        number(agent.conversation.last_seq, "recovery Agent head")?,
        row,
    ))
}
