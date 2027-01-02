use cma_conversation_types::sandbox::agent_io::{AgentActor, AgentCommand, AgentInput, AgentInputOrder, AgentSourceKind};
use cma_operation_runner::fenced_timeout::turn_worker_rules::*;
use cma_types::SubjectId;
use std::time::Duration;

fn message(order: AgentInputOrder) -> AgentCommand {
    AgentCommand::Message { input: AgentInput::text("message"), order, metadata: Default::default() }
}

#[test]
fn only_a_message_with_a_due_owner_reads_the_cooldown() {
    let owner = 17;
    let ordinary = AgentCommand::message("message");
    let steer = AgentCommand::Steer { input: AgentInput::text("steer") };
    let interrupt = AgentCommand::Interrupt;
    for (owner, command) in [(None, &ordinary), (Some(&owner), &steer), (Some(&owner), &interrupt)] {
        assert_eq!(turn_prompt_cooldown(owner, command, |_| panic!(), || 1), None);
    }
    assert_eq!(turn_prompt_cooldown(Some(&owner), &ordinary, |_| true, || -> u64 { panic!() }), None);
    assert_eq!(turn_prompt_cooldown(Some(&owner), &ordinary, |actual| {
        assert_eq!(*actual, 17);
        false
    }, || Duration::ZERO), Some(Duration::ZERO));
    let delay = Duration::from_millis(137);
    assert_eq!(turn_prompt_cooldown(Some(&owner), &ordinary, |_| false, || delay), Some(delay));
}

#[test]
fn urgent_and_channel_messages_skip_the_age_read() {
    let fast = Duration::from_millis(250);
    let channel = AgentActor::Channel {
        bridge_id: "bridge".into(), grant_id: "grant".into(), platform: "chat".into(),
        chat_id: "room".into(), sender_id: "sender".into(),
    };
    let human = AgentActor::Human { subject: SubjectId::new("owner") };
    let ordinary = AgentCommand::message("message");
    let targeted = message(AgentInputOrder::AfterTurn { turn_sequence: Some(5) });
    let expedited = message(AgentInputOrder::InterruptAfterTurn { turn_sequence: 5 });
    let interrupt = AgentCommand::Interrupt;
    for (command, actor, source) in [
        (&ordinary, &channel, AgentSourceKind::Channel),
        (&expedited, &human, AgentSourceKind::Api),
        (&expedited, &channel, AgentSourceKind::Api),
    ] {
        assert_eq!(turn_prepare_delay(command, actor, source, 23, fast, || panic!()), fast);
    }
    for (command, actor, source) in [
        (&ordinary, &human, AgentSourceKind::Api),
        (&ordinary, &human, AgentSourceKind::Channel),
        (&ordinary, &channel, AgentSourceKind::Api),
        (&targeted, &human, AgentSourceKind::Api),
        (&interrupt, &human, AgentSourceKind::Api),
    ] {
        for normal in [1, 5, 15] {
            let delay = Duration::from_secs(normal);
            assert_eq!(turn_prepare_delay(command, actor, source, 23, fast, || delay), delay);
        }
    }
}

#[test]
fn only_interrupt_after_turn_has_priority_zero() {
    for order in [AgentInputOrder::Append, AgentInputOrder::AfterTurn { turn_sequence: Some(5) },
                  AgentInputOrder::AfterLatestTurn { turn_sequence: 5 }] {
        assert_eq!(turn_queue_priority(&message(order), 23), (1, 23));
    }
    assert_eq!(turn_queue_priority(&message(AgentInputOrder::InterruptAfterTurn { turn_sequence: 5 }), 24), (0, 24));
    let interrupt: AgentCommand = AgentCommand::Interrupt;
    assert_eq!(turn_queue_priority(&interrupt, 25), (1, 25));
}
