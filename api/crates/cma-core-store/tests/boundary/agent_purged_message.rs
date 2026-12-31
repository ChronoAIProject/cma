use super::{
    agent_startup_projection::{starting, StartedStore, AT, SETTLED},
    agent_startup_refusal::{failed, purged, refused},
    agent_startup_reservation::custody,
};
use cma_core_store::{
    agent_failure_pacing::ownership::SETTLED_OPERATION,
    agent_log_segments::startup_failure::{
        projection::{FailedProjection, WITNESS},
        purged_message::{hydrate_purged_first_message, rules::*},
        worktree_refusal::StartupRollbackProof,
    },
    startup_open::WORKTREE_REFUSAL,
};
use cma_operation_runner::fenced_timeout::RollbackCause;
use layer2_core::sandbox::{
    Agent, AgentStatus, FirstMessageDelivery, FirstMessageRecord, SandboxEvent,
};
use mongodb::bson::{doc, serialize_to_bson, Bson, Document};

/// A failed Agent whose message an older rollback left queued, with the row of its Purge.
struct Purged {
    agent: Agent,
    row: Document,
}

fn older(checkout: bool) -> Purged {
    let (mut claim, context, _) = starting();
    claim.agent.hydrate_operation_fence(context.lease.op_fence);
    let queued = FirstMessageRecord::new(&claim.agent.creation_key, "Inspect", AT).unwrap();
    let proof = if checkout {
        refused(&context, true)
    } else {
        purged(&context)
    };
    let failure = failed(&claim, &context, &proof, RollbackCause::EffectRefused);
    let mut reservation = custody(&claim, &context).reservation().unwrap();
    if let StartupRollbackProof::Worktree(refusal) = &proof {
        reservation.insert("open_payload_sha256", &refusal.request_sha256);
        let marker = serialize_to_bson(refusal).unwrap();
        reservation.insert(WORKTREE_REFUSAL, marker);
    }
    let end = FailedProjection::new(&claim.agent, &claim.worktree, &failure, &reservation).unwrap();
    let event = SandboxEvent {
        sandbox_id: end.agent.sandbox_id.clone(),
        seq: 5,
        appended_at: AT.into(),
        kind: end.event_kind(),
    };
    let mut witness = end.witness::<StartedStore>(&failure, &reservation).unwrap();
    let settled = witness.remove(SETTLED).unwrap();
    witness.insert(SETTLED_OPERATION, settled.clone());
    witness.insert("sandbox_event", serialize_to_bson(&event).unwrap());
    let mut agent = end.agent;
    agent.conversation.first_message = Some(queued);
    Purged {
        agent,
        row: doc! {SETTLED_OPERATION: settled, WITNESS: witness},
    }
}

fn state(agent: &Agent) -> FirstMessageDelivery {
    agent.conversation.first_message.as_ref().unwrap().state
}

/// Give one stored field another value, or take it away.
fn change(row: &mut Document, path: &str, value: Option<Bson>) {
    let mut parts: Vec<_> = path.split('/').collect();
    let field = parts.pop().unwrap();
    let mut at = row;
    for part in parts {
        at = at.get_document_mut(part).unwrap();
    }
    let before = at.remove(field);
    assert!(
        before.is_some() && before != value,
        "{path} is stored with another value"
    );
    if let Some(value) = value {
        at.insert(field, value);
    }
}

#[test]
fn only_a_queued_message_of_a_failed_agent_waits() {
    assert!(message_waits(AgentStatus::Failed, true));
    assert!(!message_waits(AgentStatus::Failed, false));
    for status in [
        AgentStatus::Starting,
        AgentStatus::Ready,
        AgentStatus::Stopped,
        AgentStatus::Deleted,
    ] {
        assert!(!message_waits(status, true));
    }

    let Purged { mut agent, row } = older(false);
    hydrate_purged_first_message(&row, &mut agent);
    assert_eq!(state(&agent), FirstMessageDelivery::Failed);
    let first = agent.conversation.first_message.clone().unwrap();
    assert_eq!(first.failed_at.as_deref(), Some(AT));
    // A message with an end keeps it, and an Agent without a message gets none.
    hydrate_purged_first_message(&row, &mut agent);
    assert_eq!(agent.conversation.first_message, Some(first));
    agent.conversation.first_message = None;
    hydrate_purged_first_message(&row, &mut agent);
    assert_eq!(agent.conversation.first_message, None);
    let mut starting = older(false).agent;
    starting.status = AgentStatus::Starting;
    hydrate_purged_first_message(&row, &mut starting);
    assert_eq!(state(&starting), FirstMessageDelivery::Queued);
    // A refused checkout can still resume with its message.
    let Purged { mut agent, row } = older(true);
    hydrate_purged_first_message(&row, &mut agent);
    assert_eq!(state(&agent), FirstMessageDelivery::Queued);
}

#[test]
fn every_part_names_the_same_purge() {
    let text = |value: &str| Some(Bson::from(value));
    let number = |value: i64| Some(Bson::from(value));
    let receipt = |field: &str| format!("{WITNESS}/{field}");
    let mut changes = vec![
        (SETTLED_OPERATION.to_owned(), None),
        (format!("{SETTLED_OPERATION}/operation_id"), text("other")),
        (format!("{SETTLED_OPERATION}/op_fence"), number(9)),
        (
            format!("{SETTLED_OPERATION}/observation_generation"),
            number(0),
        ),
        (receipt(SETTLED_OPERATION), None),
        (receipt("reservation"), None),
        (receipt("purge_proof"), Some(Bson::Null)),
        (receipt("agent_log"), None),
        (receipt("sandbox_event"), None),
        (receipt("command_failure"), None),
    ];
    for (field, value) in [
        ("operation_id", text("other")),
        ("originating_fence", number(9)),
        ("write_fence", number(9)),
        ("authority_fence", number(9)),
        ("receiver_epoch", number(0)),
        ("receiver_epoch", number(9)),
        ("action_key", text("other")),
        ("runtime_id", text("")),
        ("runtime_id", text("other")),
        ("slot", text("other")),
        ("open_receiver", None),
        ("open_receiver/originating_fence", number(0)),
        ("open_receiver/originating_fence", number(9)),
        ("open_receiver/workspace_id", None),
        ("open_receiver/workspace_id", text("other")),
        ("open_receiver/runtime/sandbox_id", text("other")),
        ("open_receiver/runtime/generation", number(0)),
        ("open_receiver/runtime/generation", number(9)),
        ("open_receiver/runtime/home_identity", text("")),
        ("open_receiver/runtime/boot_id", text("")),
        ("open_receiver/runtime/boot_id", text("other")),
    ] {
        changes.push((receipt(&format!("reservation/{field}")), value));
    }
    for (field, value) in [
        ("kind", text("allocation")),
        ("runtime_id", text("other")),
        ("boot_id", text("other")),
        ("slot", text("other")),
        ("authority_fence", number(9)),
        ("surviving_processes", number(1)),
        ("authority", None),
        ("authority/action_key", text("other")),
        ("authority/runtime_generation", number(9)),
        ("authority/owner_epoch", number(9)),
        ("authority/owner_member", text("")),
    ] {
        changes.push((receipt(&format!("purge_proof/{field}")), value));
    }
    for (field, value) in [
        ("agent_log/agent_id", text("other")),
        ("agent_log/seq", number(0)),
        ("agent_log/seq", number(9)),
        ("agent_log/appended_at", text("2026-09-05T00:00:10Z")),
        ("agent_log/kind/from", text("ready")),
        ("agent_log/kind/to", text("stopped")),
        ("sandbox_event/sandbox_id", text("other")),
        ("sandbox_event/seq", number(0)),
        ("sandbox_event/appended_at", text("2026-09-05T00:00:10Z")),
        ("sandbox_event/kind/agent_id", text("other")),
        ("sandbox_event/kind/from", text("ready")),
        ("sandbox_event/kind/to", text("stopped")),
        ("command_failure/code", text("queue_timeout")),
        ("command_failure/at", text("2026-09-05T00:00:10Z")),
    ] {
        changes.push((receipt(field), value));
    }
    for (path, value) in changes {
        let Purged { mut agent, mut row } = older(false);
        change(&mut row, &path, value.clone());
        hydrate_purged_first_message(&row, &mut agent);
        assert_eq!(
            state(&agent),
            FirstMessageDelivery::Queued,
            "{path} {value:?}"
        );
    }
    // The settled generation belongs to this Agent, whose own counters bound the receipt.
    let Purged { mut agent, row } = older(false);
    agent.revision -= 1;
    hydrate_purged_first_message(&row, &mut agent);
    assert_eq!(state(&agent), FirstMessageDelivery::Queued);
    let Purged { mut agent, row } = older(false);
    agent.hydrate_operation_fence(2);
    hydrate_purged_first_message(&row, &mut agent);
    assert_eq!(state(&agent), FirstMessageDelivery::Queued);
}
