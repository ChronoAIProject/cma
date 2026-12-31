use std::collections::{BTreeMap, BTreeSet};

use cma_conversation_types::sandbox::answer_deliverables::DeliverableResource;
use cma_conversation_types::sandbox::task_acceptance::{
    TaskAcceptanceAction, TaskAcceptanceIntent, TaskRequirement, TaskRequirementEvidence,
};
use cma_types::ids::AgentCommandId;
use serde::{Deserialize, Serialize};

use crate::agent_log_records::{AgentLogKind, AgentPlanStep};

/// The exact identities of a delivery reading verified by its owning service.
pub struct TaskDeliveryReading<'a> {
    pub turn_sequence: u64,
    pub answer_id: &'a str,
    pub delivery_id: &'a str,
    pub resource: &'a DeliverableResource,
}

// formal: open — Prove exact first declaration and admitted retry precedence.
pub fn task_acceptance_eligible(
    intent: &TaskAcceptanceIntent,
    previous: Option<&TaskAcceptance>,
) -> bool {
    match &intent.action {
        TaskAcceptanceAction::Declare { .. } => {
            previous.is_none_or(|task| task.verdict == TaskAcceptanceVerdict::Succeeded)
        }
        TaskAcceptanceAction::Retry {
            task_id,
            after_turn_sequence,
        } => previous.is_some_and(|task| {
            &task.task_id == task_id
                && task.turn_sequence == *after_turn_sequence
                && matches!(
                    task.verdict,
                    TaskAcceptanceVerdict::NeedsAttention(_)
                        | TaskAcceptanceVerdict::Indeterminate(_)
                )
        }),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", content = "reason", rename_all = "snake_case")]
pub enum TaskAcceptanceVerdict {
    InProgress,
    Succeeded,
    NeedsAttention(TaskAcceptanceReason),
    Indeterminate(TaskAcceptanceReason),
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
    // formal: open — Prove the exact ordered set of required unconfirmed outputs.
    pub fn summary(&self) -> TaskAcceptanceSummary {
        TaskAcceptanceSummary {
            task_id: self.task_id.clone(),
            turn_sequence: self.turn_sequence,
            verdict: self.verdict,
            unconfirmed_outputs: self
                .requirements
                .iter()
                .filter_map(|item| match &item.evidence {
                    TaskRequirementEvidence::Deliverable { resource }
                        if item.required && !self.deliveries.contains_key(&item.id) =>
                    {
                        Some(resource.clone())
                    }
                    _ => None,
                })
                .collect(),
        }
    }

    // formal: open — Prove retained event order, turn binding and permitted verdict updates.
    pub fn observe_execution(&mut self, active_turn: Option<u64>, logs: &[AgentLogKind]) {
        for log in logs {
            match log {
                AgentLogKind::PlanSet { entries } if active_turn == Some(self.turn_sequence) => {
                    self.observe_plan(self.turn_sequence, entries);
                }
                AgentLogKind::ConversationGap { .. } if active_turn == Some(self.turn_sequence) => {
                    self.observe_gap(self.turn_sequence);
                }
                AgentLogKind::TurnCompleted { turn_sequence } => {
                    self.conclude(*turn_sequence, None)
                }
                AgentLogKind::TurnFailed { turn_sequence, .. } => {
                    self.conclude(*turn_sequence, Some(TaskAcceptanceReason::ExecutionFailed));
                }
                AgentLogKind::TurnInterrupted { turn_sequence } => {
                    self.conclude(*turn_sequence, Some(TaskAcceptanceReason::Interrupted));
                }
                _ => (),
            }
        }
    }

    // formal: open — Prove eligibility before canonicalization and exact retained task initialization.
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
        let (task_id, requirements) = match canonicalize(intent)?.action {
            TaskAcceptanceAction::Declare { requirements } => (command_id.clone(), requirements),
            TaskAcceptanceAction::Retry { .. } => {
                let task = previous.ok_or(conflict)?;
                (task.task_id.clone(), task.requirements.clone())
            }
        };
        Ok(Self {
            version: intent.version,
            task_id,
            turn_sequence,
            verdict: TaskAcceptanceVerdict::InProgress,
            requirements,
            completed_steps: BTreeSet::new(),
            deliveries: BTreeMap::new(),
            history_incomplete: false,
        })
    }

    // formal: open — Prove exact plan reconciliation with unique completed steps.
    pub fn observe_plan(&mut self, turn: u64, plan: &[AgentPlanStep]) {
        if self.turn_sequence != turn || self.verdict != TaskAcceptanceVerdict::InProgress {
            return;
        }
        self.completed_steps = self
            .requirements
            .iter()
            .filter_map(|requirement| {
                let TaskRequirementEvidence::PlanStep { title } = &requirement.evidence else {
                    return None;
                };
                let mut matches = plan.iter().filter(|entry| entry.title == *title);
                (matches
                    .next()
                    .is_some_and(|entry| entry.status == "completed")
                    && matches.next().is_none())
                .then(|| requirement.id.clone())
            })
            .collect();
    }

    // formal: open — Prove just the matching in-progress history is marked incomplete.
    pub fn observe_gap(&mut self, turn: u64) {
        if self.turn_sequence == turn && self.verdict == TaskAcceptanceVerdict::InProgress {
            self.history_incomplete = true;
        }
    }

    // formal: open — Prove matching in-progress turn and explicit failure precedence.
    pub fn conclude(&mut self, turn: u64, failure: Option<TaskAcceptanceReason>) {
        if self.turn_sequence != turn || self.verdict != TaskAcceptanceVerdict::InProgress {
            return;
        }
        self.verdict = match failure {
            Some(reason) => TaskAcceptanceVerdict::NeedsAttention(reason),
            None => self.evaluate(),
        };
    }

    // formal: open — Prove turn, verdict, exact required resource and no earlier receipt before writing.
    pub fn record_delivery(&mut self, reading: &TaskDeliveryReading<'_>, at: &str) -> bool {
        use TaskAcceptanceReason::{RequiredDeliverablesMissing, RequiredStepsIncomplete};
        if self.turn_sequence != reading.turn_sequence
            || !matches!(
                self.verdict,
                TaskAcceptanceVerdict::NeedsAttention(
                    RequiredDeliverablesMissing | RequiredStepsIncomplete
                )
            )
        {
            return false;
        }
        let Some(required) = self.requirements.iter().find(|item| {
            item.required && matches!(&item.evidence, TaskRequirementEvidence::Deliverable { resource } if resource == reading.resource)
        }) else { return false; };
        if self.deliveries.contains_key(&required.id) {
            return false;
        }
        self.deliveries.insert(
            required.id.clone(),
            VerifiedDelivery {
                answer_id: reading.answer_id.into(),
                delivery_id: reading.delivery_id.into(),
                verified_at: at.into(),
            },
        );
        self.verdict = self.evaluate();
        true
    }

    // formal: open — Prove the exact turn and prior answer and delivery receipt tuple.
    pub fn has_delivery_receipt(&self, reading: &TaskDeliveryReading<'_>) -> bool {
        self.turn_sequence == reading.turn_sequence
            && self.deliveries.values().any(|receipt| {
                receipt.answer_id == reading.answer_id && receipt.delivery_id == reading.delivery_id
            })
    }

    // formal: open — Prove history, required steps and deliverables precedence.
    fn evaluate(&self) -> TaskAcceptanceVerdict {
        use TaskAcceptanceReason::*;
        use TaskAcceptanceVerdict::*;
        if self.history_incomplete {
            return Indeterminate(HistoryIncomplete);
        }
        for required in self.requirements.iter().filter(|item| item.required) {
            if matches!(required.evidence, TaskRequirementEvidence::PlanStep { .. })
                && !self.completed_steps.contains(&required.id)
            {
                return NeedsAttention(RequiredStepsIncomplete);
            }
        }
        for required in self.requirements.iter().filter(|item| item.required) {
            if matches!(
                required.evidence,
                TaskRequirementEvidence::Deliverable { .. }
            ) && !self.deliveries.contains_key(&required.id)
            {
                return NeedsAttention(RequiredDeliverablesMissing);
            }
        }
        Succeeded
    }
}
