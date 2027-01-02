use cma_operation_runner::fenced_timeout::turn_worker_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_turn_prompt_cooldown<'a, O, D, F: FnOnce(&'a O) -> bool, G: FnOnce() -> D>(
    owner: Option<&'a O>, message: bool, can_start: F, cooldown: G,
)
    requires prompt_answers(owner, message, can_start, cooldown),
{
    let ghost heartbeat = can_start;
    let ghost read_delay = cooldown;
    let result = turn_prompt_cooldown(owner, message, can_start, cooldown);
    let ghost exact = match owner {
        Some(actual) if message =>
            exists|ready: bool| #[trigger] heartbeat.ensures((actual,), ready)
                && if ready { result is None } else {
                    result matches Some(delay) && read_delay.ensures((), delay)
                },
        _ => result is None,
    };
    assert(exact); // checks turn_prompt_cooldown_rule with turn_worker_client::check_turn_prompt_cooldown in fenced_timeout::turn_worker::only_a_message_with_a_due_owner_reads_the_cooldown
}

proof fn prompt_has_one_answer<'a, O, D, F: FnOnce(&'a O) -> bool, G: FnOnce() -> D>(
    owner: Option<&'a O>, message: bool, can_start: F, cooldown: G,
    first: Option<D>, second: Option<D>,
)
    requires
        prompt_answers(owner, message, can_start, cooldown),
        turn_prompt_cooldown_rule(owner, message, can_start, cooldown, first),
        turn_prompt_cooldown_rule(owner, message, can_start, cooldown, second),
    ensures first == second,
{
}

pub fn check_turn_prepare_delay<D, F: FnOnce() -> D>(
    channel_actor: bool, channel_source: bool, priority: u8, fast: D, fallback: F,
)
    requires prepare_delay_answers(channel_actor, channel_source, priority, fallback),
{
    let ghost immediate = fast;
    let ghost read_age = fallback;
    let result = turn_prepare_delay(channel_actor, channel_source, priority, fast, fallback);
    let ghost exact = if priority == 0 || channel_actor && channel_source {
        result == immediate
    } else {
        read_age.ensures((), result)
    };
    assert(exact); // checks turn_prepare_delay_rule with turn_worker_client::check_turn_prepare_delay in fenced_timeout::turn_worker::urgent_and_channel_messages_skip_the_age_read
}

proof fn delay_has_one_answer<D, F: FnOnce() -> D>(
    channel_actor: bool, channel_source: bool, priority: u8, fast: D, fallback: F, first: D, second: D,
)
    requires
        prepare_delay_answers(channel_actor, channel_source, priority, fallback),
        turn_prepare_delay_rule(channel_actor, channel_source, priority, fast, fallback, first),
        turn_prepare_delay_rule(channel_actor, channel_source, priority, fast, fallback, second),
    ensures first == second,
{
}

}
