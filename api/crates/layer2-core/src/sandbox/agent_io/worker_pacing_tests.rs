use super::*;
use crate::SubjectId;

#[test]
fn dispatched_rechecks_stop_at_terminal_and_use_only_the_injected_delay() {
    use super::super::reconcile_pacing::recheck_delay;
    for configured in [
        Duration::ZERO,
        Duration::from_secs(1),
        Duration::from_millis(125),
    ] {
        for status in [
            AgentResponseStatus::InProgress,
            AgentResponseStatus::WaitingAction,
        ] {
            assert_eq!(recheck_delay(status, configured), configured);
        }
        for status in [
            AgentResponseStatus::Completed,
            AgentResponseStatus::Failed,
            AgentResponseStatus::Cancelled,
        ] {
            assert_eq!(recheck_delay(status, configured), Duration::ZERO);
        }
    }
}

fn envelope() -> AgentCommandEnvelope {
    let command = AgentCommand::message("queued before runtime");
    AgentCommandEnvelope {
        continuation: None,
        schema_version: AGENT_IO_SCHEMA_VERSION,
        command_id: AgentCommandId::generate(),
        agent_id: crate::AgentId::generate(),
        owner: AgentOwner::Person {
            subject: SubjectId::new("owner"),
        },
        actor: AgentActor::Human {
            subject: SubjectId::new("owner"),
        },
        source: AgentCommandSource {
            kind: AgentSourceKind::Api,
            reference: "test".into(),
        },
        correlation_id: "test".into(),
        request_fingerprint: command.fingerprint().unwrap(),
        authorization: AgentAuthorizationRevision {
            replay_principal: None,
            authority_id: "fixture".into(),
            policy_revision: 1,
            grant_revision: None,
        },
        command,
    }
}

#[test]
fn fresh_api_message_rechecks_are_bounded_by_immutable_admission_age() {
    let original = envelope();
    let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_788_537_600);
    let admitted = rfc3339_at(base);
    let deadline = rfc3339_at(base + Duration::from_secs(300));
    for (age, seconds) in [
        (0, 1),
        (29, 1),
        (30, 5),
        (119, 5),
        (120, 15),
        (299, 15),
        (300, 15),
    ] {
        let now = rfc3339_at(base + Duration::from_secs(age));
        assert_eq!(
            api_message_recheck_delay(&original, &admitted, &deadline, &now),
            Duration::from_secs(seconds)
        );
    }
    let future = rfc3339_at(base + Duration::from_secs(1));
    for (at, end, now) in [
        (future.as_str(), deadline.as_str(), admitted.as_str()),
        (admitted.as_str(), admitted.as_str(), admitted.as_str()),
        ("invalid", deadline.as_str(), admitted.as_str()),
        (admitted.as_str(), "invalid", admitted.as_str()),
        (admitted.as_str(), deadline.as_str(), "invalid"),
    ] {
        assert_eq!(
            api_message_recheck_delay(&original, at, end, now),
            Duration::from_secs(15)
        );
    }
}

#[test]
fn fast_claim_rechecks_preserve_controls_and_other_sources() {
    let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_788_537_600);
    let at = rfc3339_at(base);
    let deadline = rfc3339_at(base + Duration::from_secs(300));
    let mut api = envelope();
    api.actor = AgentActor::Api {
        subject: SubjectId::new("owner"),
        delegation_id: None,
    };
    for source in [AgentSourceKind::Api, AgentSourceKind::UserInterface] {
        let mut interactive = api.clone();
        interactive.source.kind = source;
        assert_eq!(
            api_message_recheck_delay(&interactive, &at, &deadline, &at),
            Duration::from_secs(1)
        );
        let aged = rfc3339_at(base + Duration::from_secs(30));
        assert_eq!(
            api_message_recheck_delay(&interactive, &at, &deadline, &aged),
            Duration::from_secs(5)
        );
        let stale = rfc3339_at(base + Duration::from_secs(120));
        assert_eq!(
            api_message_recheck_delay(&interactive, &at, &deadline, &stale),
            Duration::from_secs(15)
        );
    }
    for source in [AgentSourceKind::Trigger, AgentSourceKind::Channel] {
        let mut other = api.clone();
        other.source.kind = source;
        assert_eq!(
            api_message_recheck_delay(&other, &at, &deadline, &at),
            Duration::from_secs(15)
        );
    }
    let mut channel = api.clone();
    channel.actor = AgentActor::Channel {
        bridge_id: "bridge".into(),
        grant_id: "grant".into(),
        platform: "platform".into(),
        chat_id: "chat".into(),
        sender_id: "sender".into(),
    };
    assert_eq!(
        api_message_recheck_delay(&channel, &at, &deadline, &at),
        Duration::from_secs(15)
    );
    api.command = AgentCommand::Interrupt;
    assert_eq!(
        api_message_recheck_delay(&api, &at, &deadline, &at),
        Duration::from_secs(15)
    );
}

#[test]
fn unclaimed_cooldown_clamps_control_retry_and_recheck_delays_to_queue_deadline() {
    let mut env = envelope();
    env.command = AgentCommand::Interrupt;
    env.request_fingerprint = env.command.fingerprint().unwrap();
    let now = SystemTime::now();
    let command = |admitted: SystemTime, deadline: SystemTime| AdmittedAgentCommand {
        queued_input: None,
        receipt: AdmissionReceipt {
            envelope: env.clone(),
            response_id: None,
            admitted_at: rfc3339_at(admitted),
            agent_order: 1,
            event_cursor: 1,
        },
        key_sha256: "a".repeat(64),
        queue_deadline: rfc3339_at(deadline),
        status: AgentResponseStatus::Queued,
        revision: 1,
        target_turn: Some(1),
        work: Default::default(),
    };
    let expired = command(now - Duration::from_secs(60), now - Duration::from_secs(1));
    assert_eq!(
        unclaimed_cooldown(&expired, Duration::from_millis(500)),
        Duration::ZERO
    );
    assert_eq!(
        unclaimed_cooldown(&expired, UNCLAIMED_RECHECK_DELAY),
        Duration::ZERO
    );
    let at_deadline = command(now - Duration::from_secs(60), now);
    assert_eq!(
        unclaimed_cooldown(&at_deadline, Duration::from_millis(500)),
        Duration::ZERO
    );
    let tight = command(now - Duration::from_secs(58), now + Duration::from_secs(2));
    let clamped = unclaimed_cooldown(&tight, UNCLAIMED_RECHECK_DELAY);
    assert!(
        clamped <= Duration::from_secs(2),
        "cooldown must not sleep past queue_deadline: got {clamped:?}"
    );
    let control = unclaimed_cooldown(&tight, Duration::from_millis(500));
    assert_eq!(control, Duration::from_millis(500));
}
