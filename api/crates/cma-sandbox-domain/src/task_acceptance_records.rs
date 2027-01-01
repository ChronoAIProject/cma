use std::collections::{BTreeMap, BTreeSet};

use cma_conversation_types::sandbox::answer_deliverables::DeliverableResource;
use cma_conversation_types::sandbox::task_acceptance::{
    TaskAcceptanceAction, TaskAcceptanceIntent, TaskRequirement, TaskRequirementEvidence,
};
use cma_types::ids::AgentCommandId;
use serde::{Deserialize, Serialize};

use crate::agent_log_records::{AgentLogKind, AgentPlanStep};

pub mod evidence;
use evidence::{
    bound_task, delivery_place, execution_step, is_open, is_same_receipt, step_is_completed,
    task_admitted, task_verdict, unconfirmed_output, BoundTask, Evidence, ExecutionStep, KeptTask,
    Reason, Receipt, Requirement, Standing, TaskRequest,
};

/// The exact identities of a delivery reading verified by its owning service.
pub struct TaskDeliveryReading<'a> {
    pub turn_sequence: u64,
    pub answer_id: &'a str,
    pub delivery_id: &'a str,
    pub resource: &'a DeliverableResource,
}

// formal: core — Pass the intent and the kept task. | task_acceptance_records::evidence::task_admitted
pub fn task_acceptance_eligible(
    intent: &TaskAcceptanceIntent,
    previous: Option<&TaskAcceptance>,
) -> bool {
    let kept = previous.map(|task| KeptTask {
        task_id: task.task_id.as_str(),
        turn: task.turn_sequence,
        standing: task.verdict.standing(),
    });
    task_admitted(task_request(intent), kept)
}

// formal: blocked — Borrow the requirements of a new task, or the name and turn of a retry. | Serde | The verifier cannot see a type whose codec is derived. | task_acceptance::each_intent_gives_its_own_request
pub fn task_request(intent: &TaskAcceptanceIntent) -> TaskRequest<'_, TaskRequirement> {
    match &intent.action {
        TaskAcceptanceAction::Declare { requirements } => TaskRequest::Declare { requirements },
        TaskAcceptanceAction::Retry {
            task_id,
            after_turn_sequence,
        } => TaskRequest::Retry {
            task_id: task_id.as_str(),
            after: *after_turn_sequence,
        },
    }
}

// formal: blocked — Compare the asked resource with a delivered one by the derived equality. | derived PartialEq | The verifier cannot see the resource type. | task_acceptance::a_delivery_goes_to_the_first_requirement_of_its_resource
fn asks_for(item: &TaskRequirement, delivered: &DeliverableResource) -> bool {
    matches!(&item.evidence, TaskRequirementEvidence::Deliverable { resource } if resource == delivered)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", content = "reason", rename_all = "snake_case")]
pub enum TaskAcceptanceVerdict {
    InProgress,
    Succeeded,
    NeedsAttention(TaskAcceptanceReason),
    Indeterminate(TaskAcceptanceReason),
}

impl TaskAcceptanceVerdict {
    // formal: blocked — Name the stored verdict for the rules. | Serde | The verifier cannot see a type whose codec is derived. | task_acceptance::each_verdict_keeps_its_name
    pub fn standing(self) -> Standing {
        match self {
            Self::InProgress => Standing::InProgress,
            Self::Succeeded => Standing::Succeeded,
            Self::NeedsAttention(reason) => Standing::NeedsAttention(reason.name()),
            Self::Indeterminate(reason) => Standing::Indeterminate(reason.name()),
        }
    }

    // formal: blocked — Store the verdict that a rule gives. | Serde | The verifier cannot see a type whose codec is derived. | task_acceptance::each_verdict_keeps_its_name
    pub fn from_standing(standing: Standing) -> Self {
        match standing {
            Standing::InProgress => Self::InProgress,
            Standing::Succeeded => Self::Succeeded,
            Standing::NeedsAttention(reason) => {
                Self::NeedsAttention(TaskAcceptanceReason::from_name(reason))
            }
            Standing::Indeterminate(reason) => {
                Self::Indeterminate(TaskAcceptanceReason::from_name(reason))
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskAcceptanceReason {
    RequiredStepsIncomplete,
    RequiredDeliverablesMissing,
    Interrupted,
    ExecutionFailed,
    HistoryIncomplete,
}

impl TaskAcceptanceReason {
    // formal: blocked — Name the stored reason for the rules. | Serde | The verifier cannot see a type whose codec is derived. | task_acceptance::each_verdict_keeps_its_name
    pub fn name(self) -> Reason {
        match self {
            Self::RequiredStepsIncomplete => Reason::RequiredStepsIncomplete,
            Self::RequiredDeliverablesMissing => Reason::RequiredDeliverablesMissing,
            Self::Interrupted => Reason::Interrupted,
            Self::ExecutionFailed => Reason::ExecutionFailed,
            Self::HistoryIncomplete => Reason::HistoryIncomplete,
        }
    }

    // formal: blocked — Store the reason that a rule gives. | Serde | The verifier cannot see a type whose codec is derived. | task_acceptance::each_verdict_keeps_its_name
    pub fn from_name(name: Reason) -> Self {
        match name {
            Reason::RequiredStepsIncomplete => Self::RequiredStepsIncomplete,
            Reason::RequiredDeliverablesMissing => Self::RequiredDeliverablesMissing,
            Reason::Interrupted => Self::Interrupted,
            Reason::ExecutionFailed => Self::ExecutionFailed,
            Reason::HistoryIncomplete => Self::HistoryIncomplete,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VerifiedDelivery {
    answer_id: String,
    delivery_id: String,
    verified_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskAcceptance {
    version: u8,
    pub task_id: AgentCommandId,
    pub turn_sequence: u64,
    pub verdict: TaskAcceptanceVerdict,
    requirements: Vec<TaskRequirement>,
    completed_steps: BTreeSet<String>,
    deliveries: BTreeMap<String, VerifiedDelivery>,
    history_incomplete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskAcceptanceSummary {
    pub task_id: AgentCommandId,
    pub turn_sequence: u64,
    pub verdict: TaskAcceptanceVerdict,
    pub unconfirmed_outputs: Vec<DeliverableResource>,
}

impl TaskAcceptance {
    // formal: blocked — Borrow a requirement and look up what is kept under its ID. | Serde, BTreeSet and BTreeMap | The verifier sees neither the requirement type nor these collections. | task_acceptance::each_requirement_gives_what_is_kept_for_it
    fn requirement<'a>(&self, item: &'a TaskRequirement) -> Requirement<'a, DeliverableResource> {
        Requirement {
            required: item.required,
            evidence: match &item.evidence {
                TaskRequirementEvidence::PlanStep { title } => Evidence::PlanStep { title },
                TaskRequirementEvidence::Deliverable { resource } => {
                    Evidence::Deliverable { resource }
                }
            },
            completed: self.completed_steps.contains(&item.id),
            delivered: self.deliveries.contains_key(&item.id),
        }
    }

    // formal: no decision — Give every requirement in its order beside what is kept for it.
    pub fn evidence(&self) -> Vec<Requirement<'_, DeliverableResource>> {
        let items = self.requirements.iter();
        items.map(|item| self.requirement(item)).collect()
    }

    // formal: core — Pass each requirement in its order. | task_acceptance_records::evidence::unconfirmed_output
    pub fn summary(&self) -> TaskAcceptanceSummary {
        let items = self.evidence().into_iter();
        TaskAcceptanceSummary {
            task_id: self.task_id.clone(),
            turn_sequence: self.turn_sequence,
            verdict: self.verdict,
            unconfirmed_outputs: items.filter_map(unconfirmed_output).cloned().collect(),
        }
    }

    // formal: core — Pass each log entry in its order and carry out the step that the rule gives. | task_acceptance_records::evidence::execution_step
    pub fn observe_execution(&mut self, active_turn: Option<u64>, logs: &[AgentLogKind]) {
        for log in logs {
            match execution_step(active_turn, self.turn_sequence, log) {
                ExecutionStep::Nothing => (),
                ExecutionStep::Plan(entries) => self.observe_plan(self.turn_sequence, entries),
                ExecutionStep::Gap => self.observe_gap(self.turn_sequence),
                ExecutionStep::Conclude { turn, failure } => {
                    self.conclude(turn, failure.map(TaskAcceptanceReason::from_name));
                }
            }
        }
    }

    // formal: core — Refuse an intent that the rule does not admit, before it is put in its canonical form. | task_acceptance_records::evidence::task_admitted
    pub fn bind<E>(
        previous: Option<&Self>,
        intent: &TaskAcceptanceIntent,
        command_id: &AgentCommandId,
        turn_sequence: u64,
        conflict: E,
        canonicalize: impl FnOnce(&TaskAcceptanceIntent) -> Result<TaskAcceptanceIntent, E>,
    ) -> Result<Self, E> {
        if !task_acceptance_eligible(intent, previous) {
            return Err(conflict);
        }
        let canonical = canonicalize(intent)?;
        let task = Self::bound(previous, &canonical, command_id).ok_or(conflict)?;
        Ok(Self::started(intent.version, task, turn_sequence))
    }

    // formal: core — Pass the canonical intent, the command and the kept task. | task_acceptance_records::evidence::bound_task
    fn bound<'a>(
        previous: Option<&'a Self>,
        canonical: &'a TaskAcceptanceIntent,
        command_id: &'a AgentCommandId,
    ) -> Option<BoundTask<'a, AgentCommandId, TaskRequirement>> {
        let kept = previous.map(|task| BoundTask {
            task_id: &task.task_id,
            requirements: &task.requirements,
        });
        bound_task(task_request(canonical), command_id, kept)
    }

    // formal: no decision — A bound task starts in progress without any evidence.
    fn started(
        version: u8,
        task: BoundTask<'_, AgentCommandId, TaskRequirement>,
        turn_sequence: u64,
    ) -> Self {
        Self {
            version,
            task_id: task.task_id.clone(),
            turn_sequence,
            verdict: TaskAcceptanceVerdict::InProgress,
            requirements: task.requirements.to_vec(),
            completed_steps: BTreeSet::new(),
            deliveries: BTreeMap::new(),
            history_incomplete: false,
        }
    }

    // formal: core — Ask whether this turn may still change the task, then read the plan. | task_acceptance_records::evidence::is_open
    pub fn observe_plan(&mut self, turn: u64, plan: &[AgentPlanStep]) {
        if is_open(self.turn_sequence, turn, self.verdict.standing()) {
            self.completed_steps = self.steps_completed_by(plan);
        }
    }

    // formal: core — Pass each requirement with the plan and keep the IDs of the completed steps. | task_acceptance_records::evidence::step_is_completed
    fn steps_completed_by(&self, plan: &[AgentPlanStep]) -> BTreeSet<String> {
        let items = self.requirements.iter();
        items
            .filter(|item| step_is_completed(self.requirement(item).evidence, plan))
            .map(|item| item.id.clone())
            .collect()
    }

    // formal: core — Ask whether this turn may still change the task, then note the gap. | task_acceptance_records::evidence::is_open
    pub fn observe_gap(&mut self, turn: u64) {
        if is_open(self.turn_sequence, turn, self.verdict.standing()) {
            self.history_incomplete = true;
        }
    }

    // formal: core — Ask whether this turn may still change the task, then settle it. | task_acceptance_records::evidence::is_open
    pub fn conclude(&mut self, turn: u64, failure: Option<TaskAcceptanceReason>) {
        if is_open(self.turn_sequence, turn, self.verdict.standing()) {
            self.settle(failure);
        }
    }

    // formal: core — Pass the failure, the gap and every requirement, then store the verdict that the rule gives. | task_acceptance_records::evidence::task_verdict
    fn settle(&mut self, failure: Option<TaskAcceptanceReason>) {
        let failure = failure.map(TaskAcceptanceReason::name);
        self.verdict = TaskAcceptanceVerdict::from_standing(task_verdict(
            failure,
            self.history_incomplete,
            &self.evidence(),
        ));
    }

    // formal: core — Pass every requirement beside the read resource, then keep the delivery at the place that the rule gives. | task_acceptance_records::evidence::delivery_place
    pub fn record_delivery(&mut self, reading: &TaskDeliveryReading<'_>, at: &str) -> bool {
        let items: Vec<_> = self
            .requirements
            .iter()
            .map(|item| (self.requirement(item), asks_for(item, reading.resource)))
            .collect();
        let standing = self.verdict.standing();
        let Some(place) =
            delivery_place(self.turn_sequence, reading.turn_sequence, standing, &items)
        else {
            return false;
        };
        self.deliveries.insert(
            self.requirements[place].id.clone(),
            VerifiedDelivery {
                answer_id: reading.answer_id.into(),
                delivery_id: reading.delivery_id.into(),
                verified_at: at.into(),
            },
        );
        self.settle(None);
        true
    }

    // formal: core — Compare the reading with each kept receipt. | task_acceptance_records::evidence::is_same_receipt
    pub fn has_delivery_receipt(&self, reading: &TaskDeliveryReading<'_>) -> bool {
        let read = Receipt {
            answer_id: reading.answer_id,
            delivery_id: reading.delivery_id,
        };
        self.deliveries.values().any(|receipt| {
            let kept = Receipt {
                answer_id: &receipt.answer_id,
                delivery_id: &receipt.delivery_id,
            };
            is_same_receipt(self.turn_sequence, reading.turn_sequence, kept, read)
        })
    }
}
