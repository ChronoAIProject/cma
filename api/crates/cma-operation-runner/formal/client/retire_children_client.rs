use cma_operation_runner::fenced_timeout::retire_children_rules::*;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

pub fn prefetch_keeps_original_rows() {
    let no = retire_agents_input::<u8>(None, 2);
    let empty = retire_agents_input(Some(Vec::<u8>::new()), 2);
    let mut one = Vec::new();
    one.push(7u8);
    let small = retire_agents_input(Some(one), 2);
    let mut two = Vec::new();
    two.push(8u8);
    two.push(6u8);
    let full = retire_agents_input(Some(two), 2);
    assert(no is Read);
    assert(empty is Empty);
    assert(small is Deferred);
    assert(full is Page);
    let ghost exact = no is Read && empty is Empty
        && (&small matches RetiredAgentInput::Deferred(rows) && rows@ =~= seq![7u8])
        && (&full matches RetiredAgentInput::Page(rows) && rows@ =~= seq![8u8, 6u8]);
    assert(exact); // checks retire_agents_input_result with retire_children_client::prefetch_keeps_original_rows in fenced_timeout::retire_children::prefetch_and_page_boundaries_keep_exact_rows
}

pub fn last_page_keeps_earlier_ids() {
    let full = retire_agents_page(2, 2, 0);
    let empty = retire_agents_page(0, 2, 0);
    let prior = retire_agents_page(0, 2, 3);
    let ghost exact = full is ReadAgain && empty is FinishedEmpty && prior is FinishedWithAgents;
    assert(exact); // checks retire_agents_page_result with retire_children_client::last_page_keeps_earlier_ids in fenced_timeout::retire_children::prefetch_and_page_boundaries_keep_exact_rows
}

pub fn format_keeps_decoder_result() {
    let legacy = retire_agents_format::<u8, u8>(Ok(None));
    let segmented = retire_agents_format::<u8, u8>(Ok(Some(9)));
    let refusal = retire_agents_format::<u8, u8>(Err(7));
    let ghost exact = legacy == Ok(RetiredAgentFormat::Legacy)
        && segmented == Ok(RetiredAgentFormat::Segmented(9))
        && refusal == Err(7);
    assert(exact); // checks retire_agents_format_result with retire_children_client::format_keeps_decoder_result in fenced_timeout::retire_children::retirement_uses_original_format_and_ordered_page_writes
}

pub fn returning_keeps_the_exact_agent_output() {
    let none = retire_agent_close::<u8, u8>(AgentCloseResult::None);
    let deferred = retire_agent_close::<u8, u8>(AgentCloseResult::Deferred(8));
    let mut ids = Vec::new();
    ids.push(17u8);
    let paged = retire_agent_close::<u8, u8>(AgentCloseResult::Paged(ids));
    let ghost exact = none.0.is_none() && none.1@.len() == 0
        && deferred.0 == Some(8) && deferred.1@.len() == 0
        && paged.0.is_none() && paged.1@ == seq![17u8];
    assert(exact); // checks retire_agent_close_result with retire_children_client::returning_keeps_the_exact_agent_output in fenced_timeout::retire_children::retirement_uses_original_format_and_ordered_page_writes
}

pub fn actual_page_writes_finish_in_order() {
    let all = retire_agent_step(Some((7u8, true)), Some(2u8), 3);
    let legacy = retire_agent_step(Some((7u8, false)), Some(2u8), 3);
    let settlements = retire_agent_step::<u8, u8>(None, None, 3);
    let complete = retire_agent_step::<u8, u8>(None, None, 0);
    let ghost exact = all == RetiredAgentStep::ExecuteSegmented(7, Some(2))
        && legacy == RetiredAgentStep::WriteLegacy(2)
        && settlements is Settle && complete is FinishPage;
    assert(exact); // checks retire_agent_step_result with retire_children_client::actual_page_writes_finish_in_order in fenced_timeout::retire_children::retirement_uses_original_format_and_ordered_page_writes
}

fn operation() -> (out: Result<Option<u8>, u8>)
    ensures out == Ok(Some(3)),
{
    Ok(Some(3))
}

fn first() -> (out: Result<Option<u8>, u8>)
    ensures out == Ok(Some(4)),
{
    Ok(Some(4))
}

pub fn terminal_keeps_complete_history_and_refusal_priority() {
    use AgentRetirementEvent::*;
    let before = AgentRetirementPreimage {
        status: AgentStatus::Working,
        turn: Some(7),
        last_sequence: 13,
        work_fence: 9,
        held_fence: Some(12),
        operation_fence: 8,
        revision: 4,
        at: "time",
    };
    let closed = retire_terminal_agent(before, operation, first);
    let deleted = retire_terminal_agent(AgentRetirementPreimage {
        status: AgentStatus::Deleted, ..before
    }, operation, first);
    let sequence = retire_terminal_agent(AgentRetirementPreimage {
        last_sequence: u64::MAX, revision: u64::MAX, ..before
    }, operation, first);
    let operation_error = retire_terminal_agent(
        AgentRetirementPreimage { last_sequence: u64::MAX, ..before },
        || -> (out: Result<Option<u8>, u8>) ensures out == Err(33), { Err(33) },
        first,
    );
    assert(closed is Ok);
    assert(sequence == Err(AgentRetirementRefusal::SequenceConflict));
    assert(operation_error == Err(AgentRetirementRefusal::Conversation(33)));
    let ghost exact = (&closed matches Ok(after)
        && after.events@ =~= seq![
            TurnInterrupted(7), Operation(3u8), FirstMessage(4u8),
            StatusChanged { from: AgentStatus::Working, to: AgentStatus::Deleted }, Deleted,
        ]
        && after.first_sequence == 14 && after.last_sequence == 18
        && after.work_fence == 13 && after.operation_fence == 9 && after.revision == 5
        && after.status is Deleted && after.at@ == "time"@)
        && deleted == Err(AgentRetirementRefusal::Conflict)
        && sequence == Err(AgentRetirementRefusal::SequenceConflict)
        && operation_error == Err(AgentRetirementRefusal::Conversation(33));
    assert(exact); // checks retire_terminal_agent_result with retire_children_client::terminal_keeps_complete_history_and_refusal_priority in fenced_timeout::retire_children::terminal_history_preserves_all_events_and_first_error
}

pub proof fn retire_terminal_agent_has_one_answer<
    'a, O, F, E,
    P: FnOnce() -> Result<Option<O>, E>,
    M: FnOnce() -> Result<Option<F>, E>,
>(
    before: AgentRetirementPreimage<'a>,
    operation: P,
    first_message: M,
    left: &Result<AgentRetirementPostimage<'a, O, F>, AgentRetirementRefusal<E>>,
    right: &Result<AgentRetirementPostimage<'a, O, F>, AgentRetirementRefusal<E>>,
)
    requires
        retire_terminal_agent_answers(before, operation, first_message),
        retire_terminal_agent_result(before, operation, first_message, left),
        retire_terminal_agent_result(before, operation, first_message, right),
    ensures
        match (left, right) {
            (Ok(left), Ok(right)) =>
                left.events@ == right.events@
                && left.first_sequence == right.first_sequence
                && left.last_sequence == right.last_sequence
                && left.work_fence == right.work_fence
                && left.operation_fence == right.operation_fence
                && left.revision == right.revision
                && left.status == right.status
                && left.at@ == right.at@,
            _ => left == right,
        },
{
    if !(before.status is Deleted) {
        if exists|observed: Option<O>| #[trigger] operation.ensures((), Ok(observed)) {
            let observed = choose|observed: Option<O>| #[trigger] operation.ensures((), Ok(observed));
            if exists|message: Option<F>| #[trigger] first_message.ensures((), Ok(message)) {
                let message = choose|message: Option<F>| #[trigger] first_message.ensures((), Ok(message));
                assert(retire_terminal_agent_numbers(before, observed, message, left));
                assert(retire_terminal_agent_numbers(before, observed, message, right));
            } else {
                assert(match left {
                    Err(AgentRetirementRefusal::Conversation(error)) => first_message.ensures((), Err(*error)),
                    _ => exists|message: Option<F>| #[trigger] first_message.ensures((), Ok(message)),
                });
                assert(match right {
                    Err(AgentRetirementRefusal::Conversation(error)) => first_message.ensures((), Err(*error)),
                    _ => exists|message: Option<F>| #[trigger] first_message.ensures((), Ok(message)),
                });
            }
        } else {
            assert(match left {
                Err(AgentRetirementRefusal::Conversation(error)) => operation.ensures((), Err(*error)),
                _ => exists|observed: Option<O>| #[trigger] operation.ensures((), Ok(observed)),
            });
            assert(match right {
                Err(AgentRetirementRefusal::Conversation(error)) => operation.ensures((), Err(*error)),
                _ => exists|observed: Option<O>| #[trigger] operation.ensures((), Ok(observed)),
            });
        }
    }
}

}
