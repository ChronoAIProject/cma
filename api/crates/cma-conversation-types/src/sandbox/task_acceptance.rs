#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use cma_types::ids::AgentCommandId;
use serde::{Deserialize, Serialize};

use super::answer_deliverables::DeliverableResource;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct TaskAcceptanceIntent {
    pub version: u8,
    pub action: TaskAcceptanceAction,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum TaskAcceptanceAction {
    Declare {
        requirements: Vec<TaskRequirement>,
    },
    Retry {
        task_id: AgentCommandId,
        after_turn_sequence: u64,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct TaskRequirement {
    pub id: String,
    pub required: bool,
    pub evidence: TaskRequirementEvidence,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum TaskRequirementEvidence {
    PlanStep { title: String },
    Deliverable { resource: DeliverableResource },
}
