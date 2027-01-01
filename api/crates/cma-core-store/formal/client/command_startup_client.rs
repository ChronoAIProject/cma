use cma_core_store::agent_commands::startup::rules::{
    agent_failed_startup, failure_is_recorded, failure_step, hold_check, hold_use, prompt_belongs_to_startup,
    release_step, startup_lease_is_usable, FailureStep, HoldCheck, HoldUse, ReadyPrompt, ReleaseStep, StoredHold,
    WaitingPrompt,
};
use vstd::prelude::*;

verus! {
    pub fn only_a_start_operation_identifies_a_startup(starts_agent: bool, fence: u64) {
        proof { reveal_strlit(""); reveal_strlit("op"); assert("op"@.len() == 2 && ""@.len() == 0); }
        let own = startup_lease_is_usable(starts_agent, false, "op", fence);
        let unnamed = startup_lease_is_usable(true, false, "", 1);
        let recovered = startup_lease_is_usable(starts_agent, true, "", 0);
        assert(own == (starts_agent && fence != 0) && !unnamed && recovered == starts_agent); // checks startup_lease_rule with command_startup_client::only_a_start_operation_identifies_a_startup in command_startup::only_a_start_operation_identifies_a_startup
    }

    pub fn a_failed_startup_keeps_its_prompt_and_hold(failed: bool, same_receipt: bool, same_hold: bool) {
        let found = agent_failed_startup(failed, same_receipt, same_hold);
        assert(found == (failed && same_receipt && same_hold)); // checks failed_startup_agent_rule with command_startup_client::a_failed_startup_keeps_its_prompt_and_hold in command_startup::a_failed_startup_keeps_its_prompt_and_hold
    }

    pub fn a_prompt_belongs_to_its_stored_startup(same_startup: bool, same_receipt: bool) {
        let known = prompt_belongs_to_startup(same_startup, Some(same_receipt));
        let unknown = prompt_belongs_to_startup(same_startup, None);
        assert(known == (same_startup && same_receipt) && unknown == same_startup); // checks startup_prompt_rule with command_startup_client::a_prompt_belongs_to_its_stored_startup in command_startup::a_prompt_belongs_to_its_stored_startup
    }

    pub fn a_failure_is_recorded_under_one_fence(failed: bool, stored: i64, same_failure: bool) {
        let fenced = failure_is_recorded(failed, Some(stored), 7, Some(same_failure));
        let unread = failure_is_recorded(failed, Some(stored), 7, None);
        let unfenced = failure_is_recorded(failed, None, 7, Some(same_failure));
        assert(fenced == (failed && stored == 7 && same_failure) && unread == (failed && stored == 7) && !unfenced); // checks recorded_failure_rule with command_startup_client::a_failure_is_recorded_under_one_fence in command_startup::a_failure_is_recorded_under_one_fence
    }

    pub fn only_an_untouched_waiting_prompt_fails(pending: bool, fenced: bool, queued: bool, untouched: bool) {
        let prompt = WaitingPrompt { pending, fenced, queued, untouched };
        let again = failure_step(true, prompt);
        let first = failure_step(false, prompt);
        assert(again == FailureStep::Confirm && (first == FailureStep::Write <==> pending && !fenced && queued && untouched) && first != FailureStep::Confirm); // checks failure_step_rule with command_startup_client::only_an_untouched_waiting_prompt_fails in command_startup::only_an_untouched_waiting_prompt_fails
    }

    pub fn a_prompt_is_released_once_for_its_ready_agent(agent_ready: bool, queued: bool, leased: bool, released_at: i64) {
        let waiting = release_step(ReadyPrompt { pending: true, released_at: Some(7), agent_ready, queued, leased }, 7);
        let released = release_step(ReadyPrompt { pending: false, released_at: Some(released_at), agent_ready, queued, leased }, 7);
        let unknown = release_step(ReadyPrompt { pending: false, released_at: None, agent_ready, queued, leased }, 7);
        assert((waiting == if agent_ready && queued && !leased { ReleaseStep::Write } else { ReleaseStep::Refuse }) && (released == if released_at == 7 { ReleaseStep::Confirm } else { ReleaseStep::Refuse }) && unknown == ReleaseStep::Refuse); // checks release_step_rule with command_startup_client::a_prompt_is_released_once_for_its_ready_agent in command_startup::a_prompt_is_released_once_for_its_ready_agent
    }

    pub fn a_hold_names_the_budget_of_its_prompt(stored: bool) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let without = hold_check(None, stored, "a");
        let own = hold_check(Some("a"), stored, "a");
        let other = hold_check(Some("b"), stored, "a");
        assert((without == if stored { HoldCheck::Refuse } else { HoldCheck::Without }) && (own == if stored { HoldCheck::Compare } else { HoldCheck::Refuse }) && other == HoldCheck::Refuse); // checks startup_hold_rule with command_startup_client::a_hold_names_the_budget_of_its_prompt in command_startup::a_hold_names_the_budget_of_its_prompt
    }

    pub fn a_used_or_foreign_hold_is_refused(turn: bool, generation: bool, certification: bool, valid_policy: bool, unchanged: bool) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let hold = StoredHold { agent: Some("a"), owner: Some("b"), turn, generation, certification, valid_policy, unchanged };
        let first = hold_use(hold, "a", None);
        let own = hold_use(hold, "a", Some("b"));
        let other_owner = hold_use(hold, "a", Some("a"));
        let other_agent = hold_use(hold, "b", Some("b"));
        let unread = hold_use(hold, "b", None);
        let nameless = hold_use(StoredHold { agent: Some("a"), owner: None, turn: false, generation: false, certification: false, valid_policy: true, unchanged: true }, "a", Some("b"));
        assert(other_owner == HoldUse::Refuse && other_agent == HoldUse::Refuse && unread == HoldUse::Refuse && nameless == HoldUse::Refuse);
        assert(first == HoldUse::ReadOwner && own == (if !turn && !generation && !certification && valid_policy && unchanged { HoldUse::Unused } else { HoldUse::Refuse })); // checks unused_hold_rule with command_startup_client::a_used_or_foreign_hold_is_refused in command_startup::a_used_or_foreign_hold_is_refused
    }
}
