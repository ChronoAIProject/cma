//! Decide which stored control receipt belongs to one Agent and which request it repeats.
use cma_sandbox_domain::{
    admission::{classify_request, AdmissionDecision, AdmissionRequest, AdmissionState},
    status::{AgentStatus, SandboxStatus},
};
#[allow(unused_imports)]
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// One stored control request; the parent module names both request types.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(
        tag = "kind",
        content = "request",
        rename_all = "snake_case",
        deny_unknown_fields
    )
)]
pub enum ControlRequest<S, D> {
    Stop(S),
    Delete(D),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlKind {
    Stop,
    Delete,
}

impl<S, D> ControlRequest<S, D> {
    // Rule — Name the kind of the stored request.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_kind_rule(self, result)))]
    pub fn kind(&self) -> ControlKind {
        match self {
            Self::Stop(_) => ControlKind::Stop,
            Self::Delete(_) => ControlKind::Delete,
        }
    }

    // Rule — Ask only the function of the stored kind, and name that kind.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        requires
            forall |request: &'a S| #[trigger] stop.requires((request,)),
            forall |request: &'a D| #[trigger] delete.requires((request,)),
            self matches Self::Stop(request) ==> forall |one: T, two: T| #[trigger] stop.ensures((request,), one) && #[trigger] stop.ensures((request,), two) ==> one == two,
            self matches Self::Delete(request) ==> forall |one: T, two: T| #[trigger] delete.ensures((request,), one) && #[trigger] delete.ensures((request,), two) ==> one == two,
        ensures request_choice_rule(self, stop, delete, result),
    ))]
    pub fn either<'a, T, F: FnOnce(&'a S) -> T, G: FnOnce(&'a D) -> T>(
        &'a self,
        stop: F,
        delete: G,
    ) -> (ControlKind, T) {
        match self {
            Self::Stop(request) => (ControlKind::Stop, stop(request)),
            Self::Delete(request) => (ControlKind::Delete, delete(request)),
        }
    }
}

/// The stored row and lineage that one receipt or Agent names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ControlSubject<'a> {
    pub agent: &'a str,
    pub worktree: &'a str,
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
}

/// The Agent state that shows how far a control request has come.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct WorkflowState<'a> {
    pub status: AgentStatus,
    pub requested: Option<&'a str>,
    pub reason: Option<&'a str>,
    pub stopped_at: Option<&'a str>,
    pub deleted_at: Option<&'a str>,
}

/// The evidence of an earlier Stop that a Delete must not change.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StopOutcome<'a, F> {
    pub reason: Option<&'a str>,
    pub stopped_at: Option<&'a str>,
    pub failure: Option<&'a F>,
}

/// The compared fields of one stored receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReceiptFacts<'a> {
    pub version: i64,
    pub operation: &'a [u8],
    pub scheduled: i64,
    pub kind: ControlKind,
    pub expected_status: AgentStatus,
    pub expected_revision: u64,
}

// Rule — Name the field that stores the receipt of each kind.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_field_rule(kind, result)))]
pub fn receipt_field(kind: ControlKind) -> &'static str {
    match kind {
        ControlKind::Stop => "control_stop_receipt",
        ControlKind::Delete => "control_delete_receipt",
    }
}

// Rule — The owner action names Delete, or Stop with its reason.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_action_rule(stop_reason, result@)))]
pub fn owner_action(stop_reason: Option<&str>) -> String {
    match stop_reason {
        Some(reason) => {
            let mut action = "stop-agent-".to_owned();
            action.push_str(reason);
            action
        }
        None => "delete-agent".to_owned(),
    }
}

// Rule — An operation ID is the prefix with 32 or 64 lowercase hexadecimal digits.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures control_id_rule(id@, valid)))]
pub fn control_id_valid(id: &[u8]) -> bool {
    if (id.len() != 36 && id.len() != 68)
        || id[0] != b'c'
        || id[1] != b't'
        || id[2] != b'l'
        || id[3] != b'_'
    {
        return false;
    }
    let mut index = 4;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            4 <= index <= id.len(), id.len() == 36 || id.len() == 68,
            id@[0] == 99, id@[1] == 116, id@[2] == 108, id@[3] == 95,
            forall |i: int| 4 <= i < index ==> crate::rules::lower_hex_digit(id@[i]),
        decreases id.len() - index
    ))]
    while index < id.len() {
        let byte = id[index];
        if !matches!(byte, b'0'..=b'9' | b'a'..=b'f') {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A Stop continues while it is pending for the same reason, and after it ended for that reason.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stop_workflow_rule(state, reason, result)))]
pub fn stop_continues(state: &WorkflowState<'_>, reason: &str) -> bool {
    if matches!(state.status, AgentStatus::Stopping) {
        let same = match state.requested {
            Some(requested) => requested == reason,
            None => false,
        };
        return same
            && state.reason.is_none()
            && state.stopped_at.is_none()
            && state.deleted_at.is_none();
    }
    let ended = matches!(
        state.status,
        AgentStatus::Stopped | AgentStatus::Deleting | AgentStatus::Deleted
    );
    let same = match state.reason {
        Some(stored) => stored == reason,
        None => false,
    };
    ended
        && state.requested.is_none()
        && same
        && state.stopped_at.is_some()
        && state.deleted_at.is_some() == matches!(state.status, AgentStatus::Deleted)
}

// Rule — A Delete continues while the Agent is deleting or deleted, and only when it was scheduled from another state.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delete_workflow_rule(state, scheduled_from, result)))]
pub fn delete_continues(state: &WorkflowState<'_>, scheduled_from: AgentStatus) -> bool {
    matches!(state.status, AgentStatus::Deleting | AgentStatus::Deleted)
        && state.requested.is_none()
        && state.deleted_at.is_some() == matches!(state.status, AgentStatus::Deleted)
        && !matches!(scheduled_from, AgentStatus::Deleting | AgentStatus::Deleted)
}

// Rule — A repeated Delete finds the same stop reason, stop time and failure as when it was scheduled.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |left: &'a F, right: &'a F| #[trigger] same.requires((left, right)),
        crate::rules::answers_once_each(same),
    ensures stop_outcome_rule(current, scheduled, same, result),
))]
pub fn stop_outcome_unchanged<'a, F, E: FnOnce(&'a F, &'a F) -> bool>(
    current: StopOutcome<'a, F>,
    scheduled: StopOutcome<'a, F>,
    same: E,
) -> bool {
    let reason = match (current.reason, scheduled.reason) {
        (Some(left), Some(right)) => left == right,
        (None, None) => true,
        _ => false,
    };
    let stopped = match (current.stopped_at, scheduled.stopped_at) {
        (Some(left), Some(right)) => left == right,
        (None, None) => true,
        _ => false,
    };
    if !reason || !stopped {
        return false;
    }
    match (current.failure, scheduled.failure) {
        (Some(left), Some(right)) => same(left, right),
        (None, None) => true,
        _ => false,
    }
}

// Rule — A Delete is answered again only while the Agent is in this Delete and its Stop outcome is unchanged. The outcome is compared only after the workflow matches.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |left: &'a F, right: &'a F| #[trigger] same.requires((left, right)),
        crate::rules::answers_once_each(same),
    ensures delete_replay_rule(state, scheduled_from, current, scheduled, same, result),
))]
pub fn delete_replayed<'a, F, E: FnOnce(&'a F, &'a F) -> bool>(
    state: &WorkflowState<'_>,
    scheduled_from: AgentStatus,
    current: StopOutcome<'a, F>,
    scheduled: StopOutcome<'a, F>,
    same: E,
) -> bool {
    delete_continues(state, scheduled_from) && stop_outcome_unchanged(current, scheduled, same)
}

// Rule — A receipt belongs to the Agent of the same lineage and owner, at its revision or an earlier one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_subject_rule(target, agent, scheduled, revision, result)))]
pub fn receipt_subject_matches(
    target: &ControlSubject<'_>,
    agent: &ControlSubject<'_>,
    scheduled: i64,
    revision: u64,
) -> bool {
    target.agent == agent.agent
        && target.worktree == agent.worktree
        && target.workspace == agent.workspace
        && target.sandbox == agent.sandbox
        && target.owner == agent.owner
        && scheduled >= 0
        && scheduled as u64 <= revision
}

// Rule — Each stored receipt belongs to the Agent. A missing receipt asks nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_receipts_subject_rule(stop, delete, agent, revision, result)))]
pub fn stored_receipts_belong(
    stop: Option<(ControlSubject<'_>, i64)>,
    delete: Option<(ControlSubject<'_>, i64)>,
    agent: &ControlSubject<'_>,
    revision: u64,
) -> bool {
    let stop = match stop {
        Some((target, scheduled)) => receipt_subject_matches(&target, agent, scheduled, revision),
        None => true,
    };
    let delete = match delete {
        Some((target, scheduled)) => receipt_subject_matches(&target, agent, scheduled, revision),
        None => true,
    };
    stop && delete
}

// Rule — Each stored receipt agrees with the workflow of the Agent, by the kind of its own request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_receipts_workflow_rule(state, stop, delete, result)))]
pub fn stored_receipts_continue(
    state: &WorkflowState<'_>,
    stop: Option<ControlRequest<&str, AgentStatus>>,
    delete: Option<ControlRequest<&str, AgentStatus>>,
) -> bool {
    let stop = match stop {
        Some(ControlRequest::Stop(reason)) => stop_continues(state, reason),
        Some(ControlRequest::Delete(from)) => delete_continues(state, from),
        None => true,
    };
    let delete = match delete {
        Some(ControlRequest::Stop(reason)) => stop_continues(state, reason),
        Some(ControlRequest::Delete(from)) => delete_continues(state, from),
        None => true,
    };
    stop && delete
}

// Rule — A stored receipt has the current version, a valid ID, the next revision, the kind of its field and a state that allowed the request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_consistent_rule(receipt, field, result)))]
pub fn receipt_consistent(receipt: &ReceiptFacts<'_>, field: ControlKind) -> bool {
    let next = match receipt.expected_revision.checked_add(1) {
        Some(next) => next <= i64::MAX as u64 && receipt.scheduled == next as i64,
        None => false,
    };
    // Some live statuses can be deleted only under a Paused parent.
    // The admission transaction checks the actual parent state.
    let allowed = match (receipt.kind, field) {
        (ControlKind::Stop, ControlKind::Stop) => receipt.expected_status.is_live(),
        (ControlKind::Delete, ControlKind::Delete) => matches!(
            classify_request(
                AdmissionState {
                    sandbox: SandboxStatus::Paused,
                    in_flight_update_target: None,
                    has_working_agent: false,
                },
                AdmissionRequest::DeleteAgent(receipt.expected_status),
            ),
            AdmissionDecision::Admit | AdmissionDecision::Preempt
        ),
        _ => false,
    };
    receipt.version == 1 && control_id_valid(receipt.operation) && next && allowed
}

// Rule — A Delete beside a Stop comes later and has another operation ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_order_rule(stop, delete, result)))]
pub fn receipts_ordered(stop: Option<(i64, &str)>, delete: Option<(i64, &str)>) -> bool {
    match (stop, delete) {
        (Some(stop), Some(delete)) => {
            let same = delete.1 == stop.1;
            delete.0 > stop.0 && !same
        }
        _ => true,
    }
}

// Rule — A request was recorded when its receipt has the same operation ID, revision and request.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |left: &'a R, right: &'a R| #[trigger] same.requires((left, right)),
        crate::rules::answers_once_each(same),
    ensures receipt_replay_rule(stored, given, same, result),
))]
pub fn receipt_replayed<'a, R, E: FnOnce(&'a R, &'a R) -> bool>(
    stored: Option<(&'a str, i64, &'a R)>,
    given: (&'a str, u64, &'a R),
    same: E,
) -> bool {
    match stored {
        Some(stored) => {
            stored.0 == given.0
                && stored.1 >= 0
                && stored.1 as u64 == given.1
                && same(stored.2, given.2)
        }
        None => false,
    }
}
