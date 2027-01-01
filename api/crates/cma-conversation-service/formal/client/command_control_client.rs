use cma_conversation_service::agent_command_service::admission_rules::{Decision, StoreEnd, Work};
use cma_conversation_service::agent_command_service::caller_rules::Credential;
use cma_conversation_service::agent_command_service::control_rules::{
    active_target, another_response, control_inspection, newer_observation, observes_stop_again, offers_send_now, runtime_support,
    supported_control, Control, SendNow, Support,
};
use cma_conversation_service::agent_command_worker::waiting_rules::WorkState;
use vstd::prelude::*;

verus! {
    pub fn no_control_without_a_conversation() {
        let full = runtime_support(true, true, true);
        let silent = runtime_support(false, true, true);
        let plain = runtime_support(true, false, false);
        let steered = runtime_support(true, false, true);
        assert(full.cancel && full.steer && full.resolve_approval && !silent.cancel && !silent.steer && !silent.resolve_approval && !plain.cancel && !plain.steer && plain.resolve_approval && steered.steer && !steered.cancel); // checks runtime_support_rule with command_control_client::no_control_without_a_conversation in command_service_rules::no_control_without_a_conversation
    }

    pub fn each_control_has_its_own_support() {
        let none = Support { cancel: false, steer: false, resolve_approval: false };
        let full = Support { cancel: true, steer: true, resolve_approval: true };
        let stop = supported_control(Support { cancel: true, ..none }, Work::Interrupt);
        let steer = supported_control(Support { steer: true, ..none }, Work::Steer);
        let answer = supported_control(Support { resolve_approval: true, ..none }, Work::Answer(Decision::Deny));
        let no_stop = supported_control(Support { cancel: false, ..full }, Work::Interrupt);
        let no_steer = supported_control(Support { steer: false, ..full }, Work::Steer);
        let no_answer = supported_control(Support { resolve_approval: false, ..full }, Work::Answer(Decision::Allow));
        let message = supported_control(full, Work::Message);
        assert(stop && steer && answer && !no_stop && !no_steer && !no_answer && !message); // checks supported_control_rule with command_control_client::each_control_has_its_own_support in command_service_rules::each_control_has_its_own_support
    }

    pub fn only_a_first_stop_skips_the_inspection() {
        let stop = Control { work: Work::Interrupt, supported: true, recovering: false, expected_revision: 4, observed_revision: 6, target_turn: 9 };
        let first = control_inspection(stop, 6, Some(9));
        let moved = control_inspection(stop, 7, Some(9));
        let again = control_inspection(Control { recovering: true, ..stop }, 6, Some(9));
        let steer = control_inspection(Control { work: Work::Steer, ..stop }, 6, Some(9));
        let missing = control_inspection(Control { supported: false, ..stop }, 6, Some(9));
        let ahead = control_inspection(Control { expected_revision: 7, ..stop }, 6, Some(9));
        let other = control_inspection(stop, 6, Some(8));
        let idle = control_inspection(stop, 6, None);
        assert(first is Skip && moved is Stale && again is Ask && steer is Ask && missing is Ask && ahead is Ask && other is Ask && idle is Ask); // checks control_inspection_rule with command_control_client::only_a_first_stop_skips_the_inspection in command_service_rules::only_a_first_stop_skips_the_inspection
    }

    pub fn only_a_conflicting_stop_is_observed_again() {
        let stop = observes_stop_again(StoreEnd::Conflict, Work::Interrupt, Some(1));
        let late = observes_stop_again(StoreEnd::Conflict, Work::Interrupt, Some(0));
        let unlimited = observes_stop_again(StoreEnd::Conflict, Work::Interrupt, None);
        let steer = observes_stop_again(StoreEnd::Conflict, Work::Steer, Some(1));
        let lost = observes_stop_again(StoreEnd::Unavailable, Work::Interrupt, Some(1));
        assert(stop && !late && !unlimited && !steer && !lost); // checks observes_stop_again_rule with command_control_client::only_a_conflicting_stop_is_observed_again in command_service_rules::only_a_conflicting_stop_is_observed_again
    }

    pub fn an_old_observation_is_refused() {
        let newer = newer_observation(7, 5, 7, 1);
        let same = newer_observation(5, 5, 5, 1);
        let back = newer_observation(6, 5, 7, 1);
        let late = newer_observation(7, 5, 7, 0);
        assert(newer && !same && !back && !late); // checks newer_observation_rule with command_control_client::an_old_observation_is_refused in command_service_rules::an_old_observation_is_refused
    }

    pub fn a_message_does_not_replace_itself(id: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let same = another_response(id, id);
        let other = another_response("a", "b");
        assert(!same && other); // checks another_response_rule with command_control_client::a_message_does_not_replace_itself in command_service_rules::a_message_does_not_replace_itself
    }

    pub fn an_ended_response_is_not_active(turn: u64) {
        let running = active_target(WorkState::Running, Some(turn), Some(turn));
        let ended = active_target(WorkState::Ended, Some(turn), Some(turn));
        let other = active_target(WorkState::Running, Some(3), Some(4));
        let unbound = active_target(WorkState::Queued, None, Some(turn));
        let idle = active_target(WorkState::Running, Some(turn), None);
        let nothing = active_target(WorkState::Queued, None, None);
        assert(running && !ended && !other && !unbound && !idle && !nothing); // checks active_target_rule with command_control_client::an_ended_response_is_not_active in command_service_rules::an_ended_response_is_not_active
    }

    pub fn send_now_needs_every_condition() {
        let view = SendNow { target_active: true, may_cancel: true, credential: Credential::Retained, store_supports: true, needs_money: false, may_operate: true, may_interact: true };
        let shown = offers_send_now(view);
        let idle = offers_send_now(SendNow { target_active: false, ..view });
        let fixed = offers_send_now(SendNow { may_cancel: false, ..view });
        let delegated = offers_send_now(SendNow { credential: Credential::Delegated, ..view });
        let old_store = offers_send_now(SendNow { store_supports: false, ..view });
        let funded = offers_send_now(SendNow { needs_money: true, ..view });
        let reader = offers_send_now(SendNow { may_operate: false, ..view });
        let operator = offers_send_now(SendNow { may_interact: false, ..view });
        assert(shown && !idle && !fixed && !delegated && !old_store && !funded && !reader && !operator); // checks offers_send_now_rule with command_control_client::send_now_needs_every_condition in command_service_rules::send_now_needs_every_condition
    }
}
