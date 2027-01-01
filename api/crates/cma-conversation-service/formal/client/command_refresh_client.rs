use cma_conversation_service::agent_command_service::admission_rules::{Decision, Refresh, Work};
use cma_conversation_service::agent_command_service::refresh_rules::{
    follows_turn, gained_binding, pinned_observation, regressed, retained_refresh, AgentState, Order, ParentState, Retained,
};
use vstd::prelude::*;

verus! {
    pub fn a_pinned_admission_is_not_observed_again(revision: u64) {
        let open = pinned_observation(None, None);
        let pinned = pinned_observation(Some(revision), None);
        let bound = pinned_observation(None, Some(revision));
        assert(!open && pinned && bound); // checks pinned_observation_rule with command_refresh_client::a_pinned_admission_is_not_observed_again in command_service_rules::a_pinned_admission_is_not_observed_again
    }

    pub fn only_a_running_turn_is_controlled_again(conversation: &str) {
        let agent = Retained {
            pinned: None, stop_requested: false, conversation: Some(conversation), runtime_generation: Some(3), booted: true,
            parent: ParentState::Active, state: AgentState::Working, active_turn: Some(9), may_interrupt: true, may_steer: true,
        };
        let message = retained_refresh(agent, Work::Message, Some(Order::Append), false);
        let latest = retained_refresh(agent, Work::Message, Some(Order::AfterLatestTurn), false);
        let ordered = retained_refresh(agent, Work::Message, Some(Order::AfterTurn), false);
        let event = retained_refresh(agent, Work::Message, Some(Order::Append), true);
        let pinned = retained_refresh(Retained { pinned: Some(None), ..agent }, Work::Message, Some(Order::Append), false);
        let stopping = retained_refresh(Retained { stop_requested: true, ..agent }, Work::Message, Some(Order::Append), false);
        let unstarted = retained_refresh(Retained { conversation: None, ..agent }, Work::Message, Some(Order::Append), false);
        let unbooted = retained_refresh(Retained { runtime_generation: None, ..agent }, Work::Message, Some(Order::Append), false);
        let silent = retained_refresh(Retained { booted: false, ..agent }, Work::Message, Some(Order::Append), false);
        let paused = retained_refresh(Retained { parent: ParentState::Other, ..agent }, Work::Message, Some(Order::Append), false);
        let ended = retained_refresh(Retained { state: AgentState::Other, ..agent }, Work::Message, Some(Order::Append), false);
        let stop = retained_refresh(agent, Work::Interrupt, None, false);
        let idle = retained_refresh(Retained { active_turn: None, ..agent }, Work::Interrupt, None, false);
        let fixed = retained_refresh(Retained { may_interrupt: false, ..agent }, Work::Interrupt, None, false);
        let steer = retained_refresh(agent, Work::Steer, None, false);
        let deaf = retained_refresh(Retained { may_steer: false, ..agent }, Work::Steer, None, false);
        let unasked = retained_refresh(agent, Work::Answer(Decision::Allow), None, false);
        let asked = retained_refresh(Retained { state: AgentState::WaitingApproval, ..agent }, Work::Answer(Decision::Abort), None, false);
        assert(message is Retained && latest is Retained && ordered is Disabled && event is Disabled && pinned is Disabled && stopping is Disabled && unstarted is Disabled && unbooted is Disabled && silent is Disabled && paused is Disabled && ended is Disabled && stop is RetainedControl && idle is Disabled && fixed is Disabled && steer is RetainedControl && deaf is Disabled && unasked is Disabled && asked is RetainedControl); // checks retained_refresh_rule with command_refresh_client::only_a_running_turn_is_controlled_again in command_service_rules::only_a_running_turn_is_controlled_again
    }

    pub fn a_message_follows_only_a_running_turn(turn: u64) {
        let running = follows_turn(Refresh::Retained, Some(turn));
        let idle = follows_turn(Refresh::Retained, None);
        let control = follows_turn(Refresh::RetainedControl, Some(turn));
        let creation = follows_turn(Refresh::Creation, Some(turn));
        assert(running && !idle && !control && !creation); // checks follows_turn_rule with command_refresh_client::a_message_follows_only_a_running_turn in command_service_rules::a_message_follows_only_a_running_turn
    }

    pub fn a_new_binding_changes_the_target(binding: u64) {
        let message = gained_binding(Refresh::Retained, Some(binding));
        let control = gained_binding(Refresh::RetainedControl, Some(binding));
        let unbound = gained_binding(Refresh::Retained, None);
        let creation = gained_binding(Refresh::Creation, Some(binding));
        assert(message && control && !unbound && !creation); // checks gained_binding_rule with command_refresh_client::a_new_binding_changes_the_target in command_service_rules::a_new_binding_changes_the_target
    }

    pub fn a_revision_never_goes_back(revision: u64)
        requires 0 < revision,
    {
        let same = regressed(revision, revision);
        let back = regressed(revision, 0);
        let ahead = regressed(0, revision);
        assert(!same && back && !ahead); // checks regressed_rule with command_refresh_client::a_revision_never_goes_back in command_service_rules::a_revision_never_goes_back
    }
}
