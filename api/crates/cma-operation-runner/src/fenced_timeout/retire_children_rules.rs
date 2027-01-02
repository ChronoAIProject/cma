//! Route the closing transaction through prefetched and paged Agent rows.

use cma_sandbox_domain::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retire_children_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetiredAgentInput<T> {
    Empty,
    Deferred(Vec<T>),
    Page(Vec<T>),
    Read,
}

/// A complete small prefetch is deferred. Full and larger prefetches seed the paged path.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures retire_agents_input_result(&prefetched, limit, &route)))]
pub fn retire_agents_input<T>(prefetched: Option<Vec<T>>, limit: usize) -> RetiredAgentInput<T> {
    match prefetched {
        None => RetiredAgentInput::Read,
        Some(rows) if rows.is_empty() && limit > 0 => RetiredAgentInput::Empty,
        Some(rows) if rows.len() < limit => RetiredAgentInput::Deferred(rows),
        Some(rows) => RetiredAgentInput::Page(rows),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetiredAgentPage {
    ReadAgain,
    FinishedEmpty,
    FinishedWithAgents,
}

/// A partial page ends after its writes and settlements. Preserve earlier Agent IDs.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures retire_agents_page_result(rows, limit, deleted, route)))]
pub fn retire_agents_page(rows: usize, limit: usize, deleted: usize) -> RetiredAgentPage {
    if rows >= limit {
        RetiredAgentPage::ReadAgain
    } else if deleted == 0 {
        RetiredAgentPage::FinishedEmpty
    } else {
        RetiredAgentPage::FinishedWithAgents
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetiredAgentFormat<T> {
    Legacy,
    Segmented(T),
}

/// The decoded format alone selects the original log writer.
#[cfg_attr(verus_keep_ghost, verus_spec(format => ensures retire_agents_format_result(&decoded, &format)))]
pub fn retire_agents_format<T, E>(
    decoded: Result<Option<T>, E>,
) -> Result<RetiredAgentFormat<T>, E> {
    match decoded {
        Err(error) => Err(error),
        Ok(None) => Ok(RetiredAgentFormat::Legacy),
        Ok(Some(actual)) => Ok(RetiredAgentFormat::Segmented(actual)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentCloseResult<Batch, Ids> {
    None,
    Deferred(Batch),
    Paged(Ids),
}

/// Preserve the exact deferred batch or the accumulated IDs, according to the completed Agent path.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures retire_agent_close_result(&closed, &out)))]
pub fn retire_agent_close<Batch, Id>(
    closed: AgentCloseResult<Batch, Vec<Id>>,
) -> (Option<Batch>, Vec<Id>) {
    match closed {
        AgentCloseResult::None => (None, Vec::new()),
        AgentCloseResult::Deferred(batch) => (Some(batch), Vec::new()),
        AgentCloseResult::Paged(ids) => (None, ids),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetiredAgentStep<Batch, Row> {
    ExecuteSegmented(Batch, Option<Row>),
    WriteLegacy(Row),
    Settle,
    FinishPage,
}

/// Keep segmented writes before legacy publication and settlement at the end of a page.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures retire_agent_step_result(&segmented, &legacy, settlements, &next)))]
pub fn retire_agent_step<Batch, Row>(
    segmented: Option<(Batch, bool)>,
    legacy: Option<Row>,
    settlements: usize,
) -> RetiredAgentStep<Batch, Row> {
    if let Some((batch, true)) = segmented {
        RetiredAgentStep::ExecuteSegmented(batch, legacy)
    } else if let Some(row) = legacy {
        RetiredAgentStep::WriteLegacy(row)
    } else if settlements > 0 {
        RetiredAgentStep::Settle
    } else {
        RetiredAgentStep::FinishPage
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AgentRetirementPreimage<'a> {
    pub status: AgentStatus,
    pub turn: Option<u64>,
    pub last_sequence: u64,
    pub work_fence: u64,
    pub held_fence: Option<u64>,
    pub operation_fence: u64,
    pub revision: u64,
    pub at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AgentRetirementEvent<Operation, First> {
    TurnInterrupted(u64),
    Operation(Operation),
    FirstMessage(First),
    StatusChanged { from: AgentStatus, to: AgentStatus },
    Deleted,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct AgentRetirementPostimage<'a, Operation, First> {
    pub events: Vec<AgentRetirementEvent<Operation, First>>,
    pub first_sequence: u64,
    pub last_sequence: u64,
    pub work_fence: u64,
    pub operation_fence: u64,
    pub revision: u64,
    pub status: AgentStatus,
    pub at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AgentRetirementRefusal<E> {
    Conflict,
    SequenceConflict,
    Conversation(E),
}

/// Retire the exact conversation observations before assigning the terminal history and fences.
#[cfg_attr(verus_keep_ghost, verus_spec(out =>
    requires retire_terminal_agent_answers(before, close_operation, close_first_message),
    ensures retire_terminal_agent_result(before, close_operation, close_first_message, &out),
))]
pub fn retire_terminal_agent<'a, Operation, First, E>(
    before: AgentRetirementPreimage<'a>,
    close_operation: impl FnOnce() -> Result<Option<Operation>, E>,
    close_first_message: impl FnOnce() -> Result<Option<First>, E>,
) -> Result<AgentRetirementPostimage<'a, Operation, First>, AgentRetirementRefusal<E>> {
    if matches!(before.status, AgentStatus::Deleted) {
        return Err(AgentRetirementRefusal::Conflict);
    }
    let operation = match close_operation() {
        Ok(operation) => operation,
        Err(error) => return Err(AgentRetirementRefusal::Conversation(error)),
    };
    let first = match close_first_message() {
        Ok(first) => first,
        Err(error) => return Err(AgentRetirementRefusal::Conversation(error)),
    };

    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost observed_operation = operation; }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost observed_first = first; }
    let mut events = Vec::new();
    if let Some(turn) = before.turn {
        events.push(AgentRetirementEvent::TurnInterrupted(turn));
    }
    if let Some(operation) = operation {
        events.push(AgentRetirementEvent::Operation(operation));
    }
    if let Some(first) = first {
        events.push(AgentRetirementEvent::FirstMessage(first));
    }
    events.push(AgentRetirementEvent::StatusChanged {
        from: before.status,
        to: AgentStatus::Deleted,
    });
    events.push(AgentRetirementEvent::Deleted);

    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let expected = retire_terminal_agent_events(before, observed_operation, observed_first);
        assert(events@ =~= expected);
        assert(2 <= events@.len() <= 5);
    }
    let Some(last_sequence) = before.last_sequence.checked_add(events.len() as u64) else {
        return Err(AgentRetirementRefusal::SequenceConflict);
    };
    let held = before.held_fence.unwrap_or(0);
    let work = if held > before.work_fence {
        held
    } else {
        before.work_fence
    };
    let Some(work_fence) = super::super::writer::next_revision(work) else {
        return Err(AgentRetirementRefusal::Conflict);
    };
    let Some(operation_fence) = super::super::writer::next_revision(before.operation_fence) else {
        return Err(AgentRetirementRefusal::Conflict);
    };
    let Some(revision) = super::super::writer::next_revision(before.revision) else {
        return Err(AgentRetirementRefusal::Conflict);
    };
    Ok(AgentRetirementPostimage {
        events,
        first_sequence: before.last_sequence + 1,
        last_sequence,
        work_fence,
        operation_fence,
        revision,
        status: AgentStatus::Deleted,
        at: before.at,
    })
}
