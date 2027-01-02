verus! {

pub open spec fn retire_agents_input_result<T>(
    prefetched: &Option<Vec<T>>, limit: usize, route: &RetiredAgentInput<T>,
) -> bool {
    match route {
        RetiredAgentInput::Read => prefetched.is_none(),
        RetiredAgentInput::Empty => prefetched matches Some(rows) && rows@.len() == 0 && limit > 0,
        RetiredAgentInput::Deferred(actual) => prefetched matches Some(rows)
            && 0 < rows@.len() < limit && actual@ == rows@,
        RetiredAgentInput::Page(actual) => prefetched matches Some(rows)
            && rows@.len() >= limit && actual@ == rows@,
    }
}

pub open spec fn retire_agents_page_result(
    rows: usize, limit: usize, deleted: usize, route: RetiredAgentPage,
) -> bool {
    match route {
        RetiredAgentPage::ReadAgain => rows >= limit,
        RetiredAgentPage::FinishedEmpty => rows < limit && deleted == 0,
        RetiredAgentPage::FinishedWithAgents => rows < limit && deleted > 0,
    }
}

pub open spec fn retire_agents_format_result<T, E>(
    observed: &Result<Option<T>, E>, format: &Result<RetiredAgentFormat<T>, E>,
) -> bool {
    match observed {
        Err(error) => *format == Err(*error),
        Ok(None) => *format == Ok(RetiredAgentFormat::Legacy),
        Ok(Some(value)) => *format == Ok(RetiredAgentFormat::Segmented(*value)),
    }
}


pub open spec fn retire_agent_close_result<Batch, Id>(
    closed: &AgentCloseResult<Batch, Vec<Id>>, out: &(Option<Batch>, Vec<Id>),
) -> bool {
    match closed {
        AgentCloseResult::None => out.0 is None && out.1@.len() == 0,
        AgentCloseResult::Deferred(batch) => out.0 == Some(*batch) && out.1@.len() == 0,
        AgentCloseResult::Paged(ids) => out.0 is None && out.1@ == ids@,
    }
}

pub open spec fn retire_agent_step_result<Batch, Row>(
    segmented: &Option<(Batch, bool)>,
    legacy: &Option<Row>,
    settlements: usize,
    next: &RetiredAgentStep<Batch, Row>,
) -> bool {
    match segmented {
        Some((batch, true)) => *next == RetiredAgentStep::ExecuteSegmented(*batch, *legacy),
        _ => match legacy {
            Some(row) => *next == RetiredAgentStep::WriteLegacy(*row),
            None if settlements > 0 => *next == RetiredAgentStep::Settle,
            None => *next == RetiredAgentStep::FinishPage,
        },
    }
}


#[verifier::prophetic]
pub open spec fn retire_terminal_agent_answers<
    O, F, E, P: FnOnce() -> Result<Option<O>, E>, M: FnOnce() -> Result<Option<F>, E>,
>(
    before: AgentRetirementPreimage<'_>, operation: P, first: M,
) -> bool {
    !(before.status is Deleted) ==> {
        &&& operation.requires(())
        &&& forall|one: Result<Option<O>, E>, other: Result<Option<O>, E>|
            #[trigger] operation.ensures((), one) && #[trigger] operation.ensures((), other) ==> one == other
        &&& forall|observed: Option<O>| #[trigger] operation.ensures((), Ok(observed)) ==> {
            &&& first.requires(())
            &&& forall|one: Result<Option<F>, E>, other: Result<Option<F>, E>|
                #[trigger] first.ensures((), one) && #[trigger] first.ensures((), other) ==> one == other
        }
    }
}

pub open spec fn retire_terminal_agent_events<O, F>(
    before: AgentRetirementPreimage<'_>, operation: Option<O>, first: Option<F>,
) -> Seq<AgentRetirementEvent<O, F>> {
    let turn = match before.turn {
        Some(turn) => seq![AgentRetirementEvent::TurnInterrupted(turn)],
        None => Seq::empty(),
    };
    let operation = match operation {
        Some(operation) => seq![AgentRetirementEvent::Operation(operation)],
        None => Seq::empty(),
    };
    let first = match first {
        Some(first) => seq![AgentRetirementEvent::FirstMessage(first)],
        None => Seq::empty(),
    };
    turn + operation + first + seq![
        AgentRetirementEvent::StatusChanged { from: before.status, to: AgentStatus::Deleted },
        AgentRetirementEvent::Deleted,
    ]
}

pub open spec fn retire_terminal_agent_numbers<O, F, E>(
    before: AgentRetirementPreimage<'_>, operation: Option<O>, first: Option<F>,
    out: &Result<AgentRetirementPostimage<'_, O, F>, AgentRetirementRefusal<E>>,
) -> bool {
    let events = retire_terminal_agent_events(before, operation, first);
    let held = if let Some(held) = before.held_fence { held } else { 0 };
    let work = if held > before.work_fence { held } else { before.work_fence };
    let last = before.last_sequence as int + events.len();
    if last > u64::MAX {
        *out == Err(AgentRetirementRefusal::SequenceConflict)
    } else if work == u64::MAX || before.operation_fence == u64::MAX || before.revision == u64::MAX {
        *out == Err(AgentRetirementRefusal::Conflict)
    } else {
        out matches Ok(after)
        && after.events@ == events
        && after.first_sequence as int == before.last_sequence as int + 1
        && after.last_sequence as int == last
        && after.work_fence as int == work as int + 1
        && after.operation_fence as int == before.operation_fence as int + 1
        && after.revision as int == before.revision as int + 1
        && after.status is Deleted
        && after.at@ == before.at@
    }
}

#[verifier::prophetic]
pub open spec fn retire_terminal_agent_result<
    O, F, E, P: FnOnce() -> Result<Option<O>, E>, M: FnOnce() -> Result<Option<F>, E>,
>(
    before: AgentRetirementPreimage<'_>, operation: P, first: M,
    out: &Result<AgentRetirementPostimage<'_, O, F>, AgentRetirementRefusal<E>>,
) -> bool {
    if before.status is Deleted {
        *out == Err(AgentRetirementRefusal::Conflict)
    } else {
        ||| out matches Err(AgentRetirementRefusal::Conversation(error))
            && operation.ensures((), Err(*error))
        ||| exists|observed: Option<O>| #[trigger] operation.ensures((), Ok(observed)) && {
            ||| out matches Err(AgentRetirementRefusal::Conversation(error)) && first.ensures((), Err(*error))
            ||| exists|message: Option<F>| #[trigger] first.ensures((), Ok(message))
                && retire_terminal_agent_numbers(before, observed, message, out)
        }
    }
}

}
