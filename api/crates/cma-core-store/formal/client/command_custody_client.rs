use cma_core_store::agent_commands::command_custody_rules::*;
use cma_conversation_types::sandbox::{
    agent_io::{AgentResponseStatus, AgentSourceKind},
    AgentOperationKind,
};
use vstd::prelude::*;

verus! {
    fn interrupt() {
        let taken = || -> (found: Result<bool, u8>) ensures found == Ok::<bool, u8>(true) { Ok(true) };
        let held = || -> (found: Result<bool, u8>) ensures found == Ok::<bool, u8>(false) { Ok(false) };
        let broken = || -> (found: Result<bool, u8>) ensures found == Err::<bool, u8>(4) { Err(4) };
        let claimed = interrupt_claimed(true, true, false, taken);
        let other = interrupt_claimed(false, true, false, taken);
        let message = interrupt_claimed(true, false, false, taken);
        let expired = interrupt_claimed(true, true, true, broken);
        let busy = interrupt_claimed(true, true, false, held);
        let failed = interrupt_claimed(true, true, false, broken);
        assert(claimed == Ok::<bool, u8>(true) && other == Ok::<bool, u8>(false) && message == Ok::<bool, u8>(false) && expired == Ok::<bool, u8>(false) && busy == Ok::<bool, u8>(false) && failed == Err::<bool, u8>(4)); // checks interrupt_claim_rule with command_custody_client::interrupt in command_custody::an_interrupt_is_claimed_only_as_the_observed_unexpired_command
    }

    fn launch() {
        let plain = LaunchReservation {
            launch_guard: false, control_guard: false, queued_target: false,
            replacement: None, requested: false, interrupt: false,
        };
        let launched = LaunchReservation { launch_guard: true, requested: true, ..plain };
        let unguarded = LaunchReservation { requested: true, ..plain };
        let unlaunched = LaunchReservation { launch_guard: true, ..plain };
        let stopping = LaunchReservation { control_guard: true, requested: true, interrupt: true, ..plain };
        let queued = LaunchReservation { queued_target: true, ..stopping };
        let replaced = LaunchReservation { replacement: Some(false), ..stopping };
        let carried = LaunchReservation { control_guard: true, interrupt: true, replacement: Some(true), ..plain };
        let (a, b) = (launch_reservation_admitted(plain), launch_reservation_admitted(launched));
        let (c, d) = (launch_reservation_admitted(unguarded), launch_reservation_admitted(unlaunched));
        let (e, f) = (launch_reservation_admitted(stopping), launch_reservation_admitted(queued));
        let (g, h) = (launch_reservation_admitted(replaced), launch_reservation_admitted(carried));
        assert(a && b && !c && !d && e && !f && !g && !h); // checks launch_reservation_rule with command_custody_client::launch in command_custody::launch_authority_needs_its_guard_or_the_interrupt_of_its_turn
    }

    fn reconciliation() {
        let yes = || -> (found: bool) ensures found { true };
        let no = || -> (found: bool) ensures !found { false };
        let undispatched = reconciliation_unchanged(false, false, no, yes);
        let ended = reconciliation_unchanged(true, true, no, yes);
        let parked = reconciliation_unchanged(true, false, yes, no);
        let unchecked = reconciliation_unchanged(true, false, yes, yes);
        let running = reconciliation_unchanged(true, false, no, no);
        assert(undispatched && ended && parked && !unchecked && !running); // checks reconciliation_unchanged_rule with command_custody_client::reconciliation in command_custody::only_a_checked_park_or_a_finished_command_is_left_alone
    }

    fn plain_target() {
        let api = plain_interrupt_target(AgentOperationKind::Interrupt, AgentSourceKind::Api, true, Some(17), Some(4));
        let page = plain_interrupt_target(AgentOperationKind::Interrupt, AgentSourceKind::UserInterface, true, Some(18), Some(5));
        let idle = plain_interrupt_target(AgentOperationKind::Interrupt, AgentSourceKind::Api, true, None, Some(4));
        let no_generation = plain_interrupt_target(AgentOperationKind::Interrupt, AgentSourceKind::Api, true, Some(17), None);
        let zero = plain_interrupt_target(AgentOperationKind::Interrupt, AgentSourceKind::Api, true, Some(17), Some(0));
        let trigger = plain_interrupt_target(AgentOperationKind::Interrupt, AgentSourceKind::Trigger, true, Some(17), Some(4));
        let organization = plain_interrupt_target(AgentOperationKind::Interrupt, AgentSourceKind::Api, false, Some(17), Some(4));
        let message = plain_interrupt_target(AgentOperationKind::SendMessage, AgentSourceKind::Api, true, Some(17), Some(4));
        assert(api == Some((17u64, 4u64)) && page == Some((18u64, 5u64)) && idle.is_none() && no_generation.is_none() && zero.is_none() && trigger.is_none() && organization.is_none() && message.is_none()); // checks plain_interrupt_target_rule with command_custody_client::plain_target in command_custody::plain_stop_targets_a_person_owned_running_turn
    }

    fn plain_response() {
        let target = (17u64, 4u64);
        let running = plain_interrupt_response(target, AgentOperationKind::SendMessage, AgentResponseStatus::InProgress, false, Some(42u64), Some(target));
        let approval = plain_interrupt_response(target, AgentOperationKind::SendMessage, AgentResponseStatus::WaitingAction, false, Some(42u64), Some(target));
        let ended = plain_interrupt_response(target, AgentOperationKind::SendMessage, AgentResponseStatus::Completed, false, Some(42u64), Some(target));
        let other_turn = plain_interrupt_response(target, AgentOperationKind::SendMessage, AgentResponseStatus::InProgress, false, Some(42u64), Some((18, 4)));
        let other_runtime = plain_interrupt_response(target, AgentOperationKind::SendMessage, AgentResponseStatus::InProgress, false, Some(42u64), Some((17, 5)));
        let guild = plain_interrupt_response(target, AgentOperationKind::SendMessage, AgentResponseStatus::InProgress, true, Some(42u64), Some(target));
        let no_response = plain_interrupt_response(target, AgentOperationKind::SendMessage, AgentResponseStatus::InProgress, false, None::<u64>, Some(target));
        let other_control = plain_interrupt_response(target, AgentOperationKind::Steer, AgentResponseStatus::InProgress, false, Some(42u64), Some(target));
        assert(running == Some(42u64) && approval == Some(42u64) && ended.is_none() && other_turn.is_none() && other_runtime.is_none() && guild.is_none() && no_response.is_none() && other_control.is_none()); // checks plain_interrupt_response_rule with command_custody_client::plain_response in command_custody::plain_stop_requires_the_exact_open_response
    }

    fn generation() {
        let legacy = interrupt_generation_matches(None, Some(4));
        let current = interrupt_generation_matches(Some(4), Some(4));
        let replacement = interrupt_generation_matches(Some(4), Some(5));
        let gone = interrupt_generation_matches(Some(4), None);
        assert(legacy && current && !replacement && !gone); // checks interrupt_generation_rule with command_custody_client::generation in command_custody::a_scoped_stop_cannot_dispatch_into_a_replacement_runtime
    }
}
