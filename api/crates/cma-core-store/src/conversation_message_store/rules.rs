#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Checkpoint and snapshot reads share the exact Agent identity filter.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures message_snapshot_key_rule(id, result)))]
pub fn snapshot_key(id: &str) -> (&'static str, &str) {
    ("_id", id)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AgentRow<T>(pub T);

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CheckpointRow<T>(pub T);

// Rule — Decode the Agent first and its checkpoint second from one stored row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures message_snapshot_order_rule(row, result)))]
pub fn snapshot_reads<T: Copy>(row: Option<T>) -> Option<(AgentRow<T>, CheckpointRow<T>)> {
    match row {
        Some(row) => Some((AgentRow(row), CheckpointRow(row))),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Publication {
    Live,
    Capacity,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommitPlan {
    pub platform_lock: bool,
    pub prepare_adoption: bool,
    pub expect_agent_on_readback: bool,
}

// Rule — Mutation takes the platform lock. Live mutation can adopt, and only live or capacity commits bind expected readback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures message_commit_plan_rule(publication, mutation, result)))]
pub fn commit_plan(publication: Publication, mutation: bool) -> CommitPlan {
    match publication {
        Publication::Live => CommitPlan {
            platform_lock: mutation,
            prepare_adoption: mutation,
            expect_agent_on_readback: true,
        },
        Publication::Capacity => CommitPlan {
            platform_lock: mutation,
            prepare_adoption: false,
            expect_agent_on_readback: true,
        },
        Publication::Other => CommitPlan {
            platform_lock: mutation,
            prepare_adoption: false,
            expect_agent_on_readback: false,
        },
    }
}
