//! Rules for the terminal write that ends one held operation.

use cma_operation_runner::fenced_timeout::QuiescenceEvidence;
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("operation_completion_rules_spec.rs");

/// What the stored row must still show when the terminal write lands.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TerminalGuard<R> {
    BeforeDeadline,
    Recorded(R),
}

/// The phase that a terminal write ends, and its guard.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct TerminalPlan<R> {
    pub phase: OpExecPhase,
    pub guard: TerminalGuard<R>,
}

/// Rule — A commit ends an executing attempt before its deadline. A rollback ends a fencing one under its recorded cause.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures terminal_plan_rule(held, rollback, plan)))]
pub fn terminal_plan<R>(held: OpExecPhase, rollback: Option<R>) -> Option<TerminalPlan<R>> {
    match (held, rollback) {
        (OpExecPhase::Executing, None) => Some(TerminalPlan {
            phase: held,
            guard: TerminalGuard::BeforeDeadline,
        }),
        (OpExecPhase::FencingRollback, Some(recorded)) => Some(TerminalPlan {
            phase: held,
            guard: TerminalGuard::Recorded(recorded),
        }),
        _ => None,
    }
}

/// Why a rollback may not end its operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RollbackRefusal {
    ForeignProof,
    RuntimeNotRetained,
}

/// Rule — A rollback needs the proof of its own authority. After that, a cancelled Pause returns to active only with the original runtime alive.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    requires crate::rules::answers_one_result(proved),
    ensures rollback_admission_rule(proved, kind, status, evidence, admitted)
))]
pub fn rollback_admission(
    proved: impl FnOnce() -> bool,
    kind: MajorOpKind,
    status: Option<&str>,
    evidence: &QuiescenceEvidence,
) -> Result<(), RollbackRefusal> {
    if !proved() {
        return Err(RollbackRefusal::ForeignProof);
    }
    let reactivated = match status {
        Some(status) => status == "active",
        None => false,
    };
    match (kind, evidence) {
        (MajorOpKind::PauseSandbox, QuiescenceEvidence::RetainedRuntime { .. }) => Ok(()),
        (MajorOpKind::PauseSandbox, _) if reactivated => Err(RollbackRefusal::RuntimeNotRetained),
        _ => Ok(()),
    }
}

/// Rule — A terminal write names the next status, and never the in-flight one again.
#[cfg_attr(verus_keep_ghost, verus_spec(status => ensures terminal_status_rule(next, in_flight, status)))]
pub fn terminal_status<'a>(next: Option<&'a str>, in_flight: &str) -> Option<&'a str> {
    match next {
        Some(status) if status != in_flight => Some(status),
        _ => None,
    }
}

/// Where the record keeps its copy of the status.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StatusCopy<R> {
    Inside(R),
    Path,
}

/// Rule — A replaced record carries the status inside. Otherwise only its status path is written.
#[cfg_attr(verus_keep_ghost, verus_spec(copy => ensures status_copy_rule(record, copy)))]
pub fn status_copy<R>(record: Option<R>) -> StatusCopy<R> {
    match record {
        Some(record) => StatusCopy::Inside(record),
        None => StatusCopy::Path,
    }
}

/// Rule — A terminal update may set, unset, increment, add and pull.
#[cfg_attr(verus_keep_ghost, verus_spec(supported => ensures supported_operator_rule(name, supported)))]
pub fn supported_operator(name: &str) -> bool {
    name == "$set" || name == "$unset" || name == "$inc" || name == "$addToSet" || name == "$pull"
}

/// Rule — The identity, the lease and the four terminal fields belong to the operation, not to its update.
#[cfg_attr(verus_keep_ghost, verus_spec(owned => ensures authority_field_rule(root, owned)))]
pub fn authority_field(root: &str) -> bool {
    root == "_id"
        || root == "op_lease"
        || root == "op_terminal_result"
        || root == "op_committed_phase"
        || root == "op_rollback_proof"
        || root == "op_rollback_cause"
}

/// One operator of a terminal update with the roots of its fields. Without
/// roots its value is not a document.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct TerminalOperator<'a> {
    pub name: &'a str,
    pub roots: Option<Vec<&'a str>>,
}

/// Why a terminal update is refused.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalUpdateRefusal {
    Shape,
    Operator,
    Authority,
}

/// Rule — One operator is refused for its shape first, then for its name, then for a field of the operation.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures terminal_operator_rule(operator, refusal)))]
pub fn terminal_operator(operator: &TerminalOperator<'_>) -> Option<TerminalUpdateRefusal> {
    let Some(roots) = &operator.roots else {
        return Some(TerminalUpdateRefusal::Shape);
    };
    if !supported_operator(operator.name) {
        return Some(TerminalUpdateRefusal::Operator);
    }
    let mut at = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            operator.roots == Some(*roots),
            update_operator(operator.name),
            at <= roots.len(),
            forall|i: int| 0 <= i < at ==> !operation_field(#[trigger] roots@[i]),
        decreases roots.len() - at,
    ))]
    while at < roots.len() {
        if authority_field(roots[at]) {
            return Some(TerminalUpdateRefusal::Authority);
        }
        at += 1;
    }
    None
}

/// Rule — The first refused operator decides about the whole update.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures terminal_update_rule(operators@, refusal)))]
pub fn terminal_update(operators: &[TerminalOperator<'_>]) -> Option<TerminalUpdateRefusal> {
    let mut at = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            at <= operators.len(),
            forall|i: int| 0 <= i < at ==> terminal_operator_rule(&#[trigger] operators@[i], None),
        decreases operators.len() - at,
    ))]
    while at < operators.len() {
        if let Some(refusal) = terminal_operator(&operators[at]) {
            return Some(refusal);
        }
        at += 1;
    }
    None
}

/// Rule — Borrow the field root up to its first dot, including an empty root.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures terminal_field_root_rule(field@, end as int)))]
pub fn terminal_field_root_len(field: &[u8]) -> usize {
    let mut end = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant end <= field.len(),
            forall |i: int| 0 <= i < end ==> #[trigger] field@[i] != b'.',
        decreases field.len() - end,
    ))]
    while end < field.len() && field[end] != b'.' {
        end += 1;
    }
    end
}

/// Rule — Only the requested BSON type projects a value. A missing or differently typed field projects absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures terminal_field_projection_rule(raw, result)))]
pub fn terminal_field<T>(raw: Option<Option<T>>) -> Option<T> {
    match raw {
        Some(Some(value)) => Some(value),
        Some(None) | None => None,
    }
}
