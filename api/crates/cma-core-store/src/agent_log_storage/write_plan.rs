//! Exact revision and custody selectors for Agent log writes.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("write_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PriorProof<'a> {
    pub identity: (&'static str, &'a str),
    pub incarnation: (&'static str, &'a str),
    pub either: &'static str,
    pub branches: [PriorRevision; 2],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PriorRevision {
    EarlierHead {
        comparison: &'static str,
        head: (&'static str, i64),
    },
    SameHeadEarlierAgent {
        head: (&'static str, i64),
        comparison: &'static str,
        agent: (&'static str, i64),
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures agent_log_prior_proof_fence(id, incarnation, head, agent, plan)))]
pub fn prior_proof<'a>(id: &'a str, incarnation: &'a str, head: i64, agent: i64) -> PriorProof<'a> {
    PriorProof {
        identity: ("_id", id),
        incarnation: ("head.incarnation", incarnation),
        either: "$or",
        branches: [
            PriorRevision::EarlierHead {
                comparison: "$lt",
                head: ("head.revision", head),
            },
            PriorRevision::SameHeadEarlierAgent {
                head: ("head.revision", head),
                comparison: "$lt",
                agent: ("agent_revision", agent),
            },
        ],
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedAgent<'a> {
    pub identity: (&'static str, &'a str),
    pub incarnation: (&'static str, &'a str),
    pub agent_revision: (&'static str, i64),
    pub head_revision: (&'static str, i64),
    pub update: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures agent_log_prepared_agent_fence(id, incarnation, agent, head, plan)))]
pub fn prepared_agent<'a>(
    id: &'a str,
    incarnation: &'a str,
    agent: i64,
    head: i64,
) -> PreparedAgent<'a> {
    PreparedAgent {
        identity: ("_id", id),
        incarnation: ("agent_log_incarnation", incarnation),
        agent_revision: ("revision", agent),
        head_revision: ("agent_log_head_revision", head),
        update: "$set",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const AGENT_LOG_GATES: &str = "agent_log_gates";

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct GateFence<'a> {
    pub collection: &'static str,
    pub identity: (&'static str, &'a str),
    pub format: (&'static str, i64),
    pub revision: (&'static str, i64),
    pub admission: (&'static str, i64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct EnabledGate<'a> {
    pub fence: GateFence<'a>,
    pub policy: (&'static str, bool),
    pub update: &'static str,
    pub delta: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures agent_log_gate_replacement(id, revision, admission, plan)))]
pub fn gate_replacement(id: &str, revision: i64, admission: i64) -> GateFence<'_> {
    GateFence {
        collection: AGENT_LOG_GATES,
        identity: ("_id", id),
        format: ("format_version", 1),
        revision: ("revision", revision),
        admission: ("admission_fence", admission),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures agent_log_gate_increment(id, revision, admission, plan)))]
pub fn gate_increment(id: &str, revision: i64, admission: i64) -> EnabledGate<'_> {
    EnabledGate {
        fence: gate_replacement(id, revision, admission),
        policy: ("policy.enabled", true),
        update: "$inc",
        delta: 1,
    }
}
