//! What a task still has to show, and which verdict its evidence gives.
use crate::agent_log_records::{AgentLogKind, AgentPlanStep};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("evidence_spec.rs");

/// Why a task did not succeed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    RequiredStepsIncomplete,
    RequiredDeliverablesMissing,
    Interrupted,
    ExecutionFailed,
    HistoryIncomplete,
}

/// Where a task stands.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    InProgress,
    Succeeded,
    NeedsAttention(Reason),
    Indeterminate(Reason),
}

/// What an intent asks for.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub enum TaskRequest<'a, R> {
    Declare { requirements: &'a [R] },
    Retry { task_id: &'a str, after: u64 },
}

/// The kept task that a new intent meets.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct KeptTask<'a> {
    pub task_id: &'a str,
    pub turn: u64,
    pub standing: Standing,
}

/// The name and the requirements that a turn works on.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoundTask<'a, I, R> {
    pub task_id: &'a I,
    pub requirements: &'a [R],
}

/// What a requirement asks for.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evidence<'a, D> {
    PlanStep { title: &'a str },
    Deliverable { resource: &'a D },
}

/// A requirement beside what is kept for it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Requirement<'a, D> {
    pub required: bool,
    pub evidence: Evidence<'a, D>,
    /// Whether the step is among the completed ones.
    pub completed: bool,
    /// Whether a delivery is kept.
    pub delivered: bool,
}

/// What one log entry means for a task.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionStep<'a> {
    Nothing,
    Plan(&'a [AgentPlanStep]),
    Gap,
    Conclude { turn: u64, failure: Option<Reason> },
}

/// The two names of a delivery.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Receipt<'a> {
    pub answer_id: &'a str,
    pub delivery_id: &'a str,
}

// Rule — A new task needs no task before it or one that succeeded. A retry names the kept task and its turn, and only a task without success is repeated.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures task_admission_rule(request, previous, admitted)))]
pub fn task_admitted<R>(request: TaskRequest<'_, R>, previous: Option<KeptTask<'_>>) -> bool {
    match (request, previous) {
        (TaskRequest::Declare { .. }, None) => true,
        (TaskRequest::Declare { .. }, Some(task)) => matches!(task.standing, Standing::Succeeded),
        (TaskRequest::Retry { .. }, None) => false,
        (TaskRequest::Retry { task_id, after }, Some(task)) => {
            task.task_id == task_id
                && task.turn == after
                && matches!(
                    task.standing,
                    Standing::NeedsAttention(_) | Standing::Indeterminate(_)
                )
        }
    }
}

// Rule — A new task is named after its command and has the declared requirements. A retry keeps the name and the requirements of the kept task.
#[cfg_attr(verus_keep_ghost, verus_spec(bound => ensures bound_task_rule(request, command, previous, bound)))]
pub fn bound_task<'a, I, R>(
    request: TaskRequest<'a, R>,
    command: &'a I,
    previous: Option<BoundTask<'a, I, R>>,
) -> Option<BoundTask<'a, I, R>> {
    match request {
        TaskRequest::Declare { requirements } => Some(BoundTask {
            task_id: command,
            requirements,
        }),
        TaskRequest::Retry { .. } => previous,
    }
}

// Rule — A plan and a gap count only in the active turn of the task. The end of a turn names its own turn, and a failed or interrupted turn also gives its reason.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures execution_step_rule(active, own, log, step)))]
pub fn execution_step<G>(
    active: Option<u64>,
    own: u64,
    log: &AgentLogKind<G>,
) -> ExecutionStep<'_> {
    let active = match active {
        Some(active) => active == own,
        None => false,
    };
    match log {
        AgentLogKind::PlanSet { entries } => {
            if active {
                ExecutionStep::Plan(entries.as_slice())
            } else {
                ExecutionStep::Nothing
            }
        }
        AgentLogKind::ConversationGap { .. } => {
            if active {
                ExecutionStep::Gap
            } else {
                ExecutionStep::Nothing
            }
        }
        AgentLogKind::TurnCompleted { turn_sequence } => ExecutionStep::Conclude {
            turn: *turn_sequence,
            failure: None,
        },
        AgentLogKind::TurnFailed { turn_sequence, .. } => ExecutionStep::Conclude {
            turn: *turn_sequence,
            failure: Some(Reason::ExecutionFailed),
        },
        AgentLogKind::TurnInterrupted { turn_sequence } => ExecutionStep::Conclude {
            turn: *turn_sequence,
            failure: Some(Reason::Interrupted),
        },
        _ => ExecutionStep::Nothing,
    }
}

// Rule — Only a task in progress changes, and only by its own turn.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures task_open_rule(own, turn, standing, open)))]
pub fn is_open(own: u64, turn: u64, standing: Standing) -> bool {
    own == turn && matches!(standing, Standing::InProgress)
}

// Rule — A step is completed when exactly one entry of the plan has its title, and that entry says so.
#[cfg_attr(verus_keep_ghost, verus_spec(done => ensures completed_step_rule(evidence, plan@, done)))]
pub fn step_is_completed<D>(evidence: Evidence<'_, D>, plan: &[AgentPlanStep]) -> bool {
    let title = match evidence {
        Evidence::PlanStep { title } => title,
        Evidence::Deliverable { .. } => return false,
    };
    let mut found: Option<usize> = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= plan.len(), evidence == (Evidence::<'_, D>::PlanStep { title }), only_entry(plan@, title@, index as int, found),
        decreases plan.len() - index,
    ))]
    while index < plan.len() {
        if plan[index].title.as_str() == title {
            if found.is_some() {
                return false;
            }
            found = Some(index);
        }
        index += 1;
    }
    match found {
        Some(place) => {
            let done = plan[place].status.as_str() == "completed";
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(done ==> one_completed(plan@, title@, place as int)); }
            done
        }
        None => false,
    }
}

/// Whether a required step, or else a required delivery, is still missing.
#[cfg_attr(verus_keep_ghost, verus_spec(missing => ensures missing == something_missing(items@, delivery)))]
fn is_missing<D>(items: &[Requirement<'_, D>], delivery: bool) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= items.len(), forall|i: int| 0 <= i < index ==> !item_missing(#[trigger] items@[i], delivery),
        decreases items.len() - index,
    ))]
    while index < items.len() {
        let item = &items[index];
        let missing = match item.evidence {
            Evidence::PlanStep { .. } => !delivery && !item.completed,
            Evidence::Deliverable { .. } => delivery && !item.delivered,
        };
        if item.required && missing {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(item_missing(items@[index as int], delivery)); }
            return true;
        }
        index += 1;
    }
    false
}

// Rule — A failure decides alone. Without one, a gap in the history comes first, then a missing required step, then a missing required delivery.
#[cfg_attr(verus_keep_ghost, verus_spec(verdict => ensures task_verdict_rule(failure, incomplete, items@, verdict)))]
pub fn task_verdict<D>(
    failure: Option<Reason>,
    incomplete: bool,
    items: &[Requirement<'_, D>],
) -> Standing {
    if let Some(reason) = failure {
        return Standing::NeedsAttention(reason);
    }
    if incomplete {
        Standing::Indeterminate(Reason::HistoryIncomplete)
    } else if is_missing(items, false) {
        Standing::NeedsAttention(Reason::RequiredStepsIncomplete)
    } else if is_missing(items, true) {
        Standing::NeedsAttention(Reason::RequiredDeliverablesMissing)
    } else {
        Standing::Succeeded
    }
}

// Rule — A later delivery counts for its own turn while steps or deliveries are missing. It goes to the first required delivery of the same resource, and only when nothing is kept there.
#[cfg_attr(verus_keep_ghost, verus_spec(place => ensures delivery_place_rule(own, turn, standing, items@, place)))]
pub fn delivery_place<D>(
    own: u64,
    turn: u64,
    standing: Standing,
    items: &[(Requirement<'_, D>, bool)],
) -> Option<usize> {
    let awaited = matches!(
        standing,
        Standing::NeedsAttention(
            Reason::RequiredDeliverablesMissing | Reason::RequiredStepsIncomplete
        )
    );
    if own != turn || !awaited {
        return None;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= items.len(), delivery_awaited(own, turn, standing),
            forall|i: int| 0 <= i < index ==> !same_delivery(#[trigger] items@[i]),
        decreases items.len() - index,
    ))]
    while index < items.len() {
        let (item, same) = &items[index];
        if item.required && matches!(item.evidence, Evidence::Deliverable { .. }) && *same {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(first_delivery(items@, index as int)); }
            return if item.delivered { None } else { Some(index) };
        }
        index += 1;
    }
    None
}

// Rule — A kept receipt confirms a delivery with the same turn, answer and delivery name.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_receipt_rule(own, turn, kept, read, same)))]
pub fn is_same_receipt(own: u64, turn: u64, kept: Receipt<'_>, read: Receipt<'_>) -> bool {
    own == turn && kept.answer_id == read.answer_id && kept.delivery_id == read.delivery_id
}

// Rule — A required delivery that is not kept is listed as unconfirmed.
#[cfg_attr(verus_keep_ghost, verus_spec(output => ensures unconfirmed_output_rule(item, output)))]
pub fn unconfirmed_output<'a, D>(item: Requirement<'a, D>) -> Option<&'a D> {
    match item.evidence {
        Evidence::Deliverable { resource } => {
            if item.required && !item.delivered {
                Some(resource)
            } else {
                None
            }
        }
        Evidence::PlanStep { .. } => None,
    }
}
