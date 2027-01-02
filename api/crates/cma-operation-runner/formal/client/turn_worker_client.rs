use cma_conversation_types::sandbox::agent_io::{AgentActor, AgentCommand, AgentInputOrder, AgentSourceKind};
use cma_operation_runner::fenced_timeout::turn_worker_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_turn_prompt_cooldown<'a, C, M, O, D, F: FnOnce(&'a O) -> bool, G: FnOnce() -> D>(
    owner: Option<&'a O>, command: &AgentCommand<C, M>, can_start: F, cooldown: G,
)
    requires prompt_answers(owner, command, can_start, cooldown),
{
    let ghost heartbeat = can_start;
    let ghost read_delay = cooldown;
    let result = turn_prompt_cooldown(owner, command, can_start, cooldown);
    let ghost exact = match owner {
        Some(actual) if command is Message =>
            exists|ready: bool| #[trigger] heartbeat.ensures((actual,), ready)
                && if ready { result is None } else {
                    result matches Some(delay) && read_delay.ensures((), delay)
                },
        _ => result is None,
    };
    assert(exact); // checks turn_prompt_cooldown_rule with turn_worker_client::check_turn_prompt_cooldown in fenced_timeout::turn_worker::only_a_message_with_a_due_owner_reads_the_cooldown
}

proof fn prompt_has_one_answer<'a, C, M, O, D, F: FnOnce(&'a O) -> bool, G: FnOnce() -> D>(
    owner: Option<&'a O>, command: &AgentCommand<C, M>, can_start: F, cooldown: G,
    first: Option<D>, second: Option<D>,
)
    requires
        prompt_answers(owner, command, can_start, cooldown),
        turn_prompt_cooldown_rule(owner, command, can_start, cooldown, first),
        turn_prompt_cooldown_rule(owner, command, can_start, cooldown, second),
    ensures first == second,
{
}

pub fn check_turn_prepare_delay<C, M, D, F: FnOnce() -> D>(
    command: &AgentCommand<C, M>, actor: &AgentActor, source: AgentSourceKind, fast: D, fallback: F,
)
    requires prepare_delay_answers(command, actor, source, fallback),
{
    let ghost immediate = fast;
    let ghost read_age = fallback;
    let result = turn_prepare_delay(command, actor, source, 17, fast, fallback);
    let ghost expedited = *command matches AgentCommand::Message {
        order: AgentInputOrder::InterruptAfterTurn { .. }, ..
    };
    let ghost exact = if expedited || actor is Channel && source is Channel {
        result == immediate
    } else {
        read_age.ensures((), result)
    };
    assert(exact); // checks turn_prepare_delay_rule with turn_worker_client::check_turn_prepare_delay in fenced_timeout::turn_worker::urgent_and_channel_messages_skip_the_age_read
}

proof fn delay_has_one_answer<C, M, D, F: FnOnce() -> D>(
    command: &AgentCommand<C, M>, actor: &AgentActor, source: AgentSourceKind, fast: D, fallback: F, first: D, second: D,
)
    requires
        prepare_delay_answers(command, actor, source, fallback),
        turn_prepare_delay_rule(command, actor, source, fast, fallback, first),
        turn_prepare_delay_rule(command, actor, source, fast, fallback, second),
    ensures first == second,
{
}

pub fn check_turn_queue_priority<C, M>(command: &AgentCommand<C, M>, admission: u64) {
    let result = turn_queue_priority(command, admission);
    let ghost expedited = *command matches AgentCommand::Message {
        order: AgentInputOrder::InterruptAfterTurn { .. }, ..
    };
    assert(result.1 == admission && (result.0 == 0 <==> expedited) && (result.0 == 1 <==> !expedited)); // checks turn_queue_priority_rule with turn_worker_client::check_turn_queue_priority in fenced_timeout::turn_worker::only_interrupt_after_turn_has_priority_zero
}

}
