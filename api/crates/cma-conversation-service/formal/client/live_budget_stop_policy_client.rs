use cma_conversation_service::live_budget_stop_policy::{
    budget_stop_current_input, budget_stop_observation, budget_stop_retained, budget_stop_scope,
    BudgetStopObservation, BudgetStopStamp,
};
use cma_conversation_service::live_budget_stop_policy::{
    budget_stop_sender_one_answer,
    budget_stop_current_input_rule,
    budget_sender_answers_once,
};
use vstd::prelude::*;

verus! {

proof fn disclose_live_budget_stop_policy_answer<T, R: FnOnce() -> T>(read: R, answer: T)
    requires
        read.requires(()),
        read.ensures((), answer),
        forall |other: T| #[trigger] read.ensures((), other) ==> other == answer,
    ensures budget_sender_answers_once(read),
{
    assert forall |first: T, second: T|
        #[trigger] read.ensures((), first) && #[trigger] read.ensures((), second)
        implies first == second by {}
}

pub fn check_budget_stop_scope() {
    proof { reveal_strlit("agent-a"); reveal_strlit("agent-b"); }
    let stop = BudgetStopStamp { agent: "agent-a", generation: 3, turn: 5, reason: 2 };
    let exact = budget_stop_scope("agent-a", 3, stop);
    let stale = budget_stop_scope("agent-a", 4, stop);
    let other = budget_stop_scope("agent-b", 3, stop);
    assert(exact && !stale && !other); // checks budget_stop_scope_rule with live_budget_stop_policy_client::check_budget_stop_scope in live_budget_stop_policy::requires_the_exact_agent_and_runtime_generation
}

pub fn check_budget_stop_retained() {
    proof { reveal_strlit("agent-a"); reveal_strlit("agent-b"); }
    let original = BudgetStopStamp { agent: "agent-a", generation: 3, turn: 5, reason: 2 };
    let changed_agent = BudgetStopStamp { agent: "agent-b", generation: 3, turn: 5, reason: 2 };
    let changed_generation = BudgetStopStamp { agent: "agent-a", generation: 4, turn: 5, reason: 2 };
    let changed_turn = BudgetStopStamp { agent: "agent-a", generation: 3, turn: 6, reason: 2 };
    let changed_reason = BudgetStopStamp { agent: "agent-a", generation: 3, turn: 5, reason: 3 };
    let exact = budget_stop_retained(original, Some(original));
    let other_agent = budget_stop_retained(original, Some(changed_agent));
    let other_generation = budget_stop_retained(original, Some(changed_generation));
    let other_turn = budget_stop_retained(original, Some(changed_turn));
    let other_reason = budget_stop_retained(original, Some(changed_reason));
    let absent = budget_stop_retained(original, None);
    assert(exact && !other_agent && !other_generation && !other_turn && !other_reason && !absent); // checks budget_stop_retained_rule with live_budget_stop_policy_client::check_budget_stop_retained in live_budget_stop_policy::reread_requires_all_four_original_stop_fields
}

pub fn check_budget_stop_observation(original: u64) {
    let found = budget_stop_observation::<u64, ()>(Ok(Some(original)));
    let missing = budget_stop_observation::<u64, ()>(Ok(None));
    let failed = budget_stop_observation::<u64, ()>(Err(()));
    assert(found == BudgetStopObservation::Observed(original) && missing is Retry && failed is Unavailable); // checks budget_stop_observation_rule with live_budget_stop_policy_client::check_budget_stop_observation in live_budget_stop_policy::keeps_observed_absent_and_unavailable_separate
}

pub fn check_budget_stop_current_input() {
    let stop = BudgetStopStamp { agent: "agent-a", generation: 3, turn: 5, reason: 2 };
    let sender = || -> (input: Option<u64>) ensures input == Some(19) { Some(19) };
    proof { disclose_live_budget_stop_policy_answer(sender, Some(19u64)); }
    let current = budget_stop_current_input("agent-a", 3, stop, sender);
    let sender = || -> (input: Option<u64>) ensures input == Some(19) { Some(19) };
    let stale = budget_stop_current_input("agent-a", 4, stop, sender);
    assert(current == Some(19) && stale is None); // checks budget_stop_current_input_rule with live_budget_stop_policy_client::check_budget_stop_current_input in live_budget_stop_policy::reads_the_sender_only_for_the_current_stop
}


proof fn budget_stop_current_input_has_one_result<Input, R: FnOnce() -> Option<Input>>(
    agent: &str, generation: u64, stop: BudgetStopStamp<'_>, read: R, first: Option<Input>, second: Option<Input>,
)
    requires
        budget_stop_sender_one_answer(agent, generation, stop, read),
        budget_stop_current_input_rule(agent, generation, stop, read, first),
        budget_stop_current_input_rule(agent, generation, stop, read, second),
    ensures first == second,
{
}
}
