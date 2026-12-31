use cma_types::ids::AgentCommandId;
use serde::{Deserialize, Serialize};

use super::answer_deliverables::DeliverableResource;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskAcceptanceIntent {
    pub version: u8,
    pub action: TaskAcceptanceAction,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum TaskAcceptanceAction {
    Declare {
        requirements: Vec<TaskRequirement>,
    },
    Retry {
        task_id: AgentCommandId,
        after_turn_sequence: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskRequirement {
    pub id: String,
    pub required: bool,
    pub evidence: TaskRequirementEvidence,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TaskRequirementEvidence {
    PlanStep { title: String },
    Deliverable { resource: DeliverableResource },
}
