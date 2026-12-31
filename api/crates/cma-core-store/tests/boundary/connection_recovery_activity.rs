use cma_core_store::connection_recovery_activity::{
    activity_time, completed_update, is_connection_completion, project_head, COMPLETED,
};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    Agent, AgentLogEntry, AgentLogKind, AgentStatus, AgentStopReason,
};
use mongodb::bson::{doc, Document};
use serde_json::json;

const SCHEDULED: &str = "quiet_connection_recovery_schedule_v1";
const WORKED: &str = "2026-09-05T00:20:00Z";
const HEAD: &str = "2026-09-05T00:27:00Z";
const DONE: &str = "2026-09-05T00:28:00Z";

fn entry(seq: u64, at: &str, payload: serde_json::Value) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: super::retained_decisions::agent().id,
        seq,
        appended_at: at.into(),
        kind: AgentLogKind::Historical {
            payload,
            preparation_failure: None,
        },
    }
}

fn completion(seq: u64, at: &str) -> AgentLogEntry {
    entry(
        seq,
        at,
        json!({"type": "work_step_completed", "step": "publish_connection"}),
    )
}

fn restarting() -> Agent {
    let mut agent = super::retained_decisions::agent();
    agent.status = AgentStatus::Restarting;
    agent.conversation.conversation_id = Some("conversation".into());
    agent.conversation.last_seq = 40;
    agent.hydrate_operation_lease(ActiveOpLease::successor(
        None,
        "restart".into(),
        MajorOpKind::RestartAgent,
        "worker".into(),
        1_000,
    ));
    agent
}

fn ready(current: &Agent) -> Agent {
    let mut next = current.clone();
    next.hydrate_operation_lease(None);
    next.status = AgentStatus::Ready;
    next.conversation.last_seq += 1;
    next
}

fn scheduled(agent: &Agent) -> Document {
    doc! { SCHEDULED: {
        "conversation_id": "conversation",
        "generation": 4_i64,
        "previous_seq": 40_i64,
        "fence": agent.operation_lease().unwrap().op_fence as i64,
        "due_at": &agent.work.ready_at,
    } }
}

fn clock(seq: i64, appended_at: &str, activity_at: &str) -> Document {
    doc! {
        "conversation_id": "conversation",
        "generation": 4_i64,
        "seq": seq,
        "appended_at": appended_at,
        "activity_at": activity_at,
    }
}

#[test]
fn only_the_historical_connection_step_is_recognized() {
    assert!(is_connection_completion(&completion(1, HEAD)));
    for payload in [
        json!({"type": "work_step_completed", "step": "close_process"}),
        json!({"type": "work_step_started", "step": "publish_connection"}),
        json!({"type": "work_step_completed"}),
        json!({"type": 7, "step": "publish_connection"}),
        json!(null),
    ] {
        assert!(!is_connection_completion(&entry(1, HEAD, payload)));
    }
    let mut other = completion(1, HEAD);
    other.kind = AgentLogKind::Deleted;
    assert!(!is_connection_completion(&other));
}

#[test]
fn the_retained_clock_belongs_to_the_verified_head() {
    let mut agent = ready(&restarting());
    agent.conversation.last_seq = 40;
    let head = completion(40, HEAD);
    let row = doc! { COMPLETED: clock(40, HEAD, WORKED) };
    assert_eq!(activity_time(&row, &agent, &head).as_deref(), Some(WORKED));
    let same = doc! { COMPLETED: clock(40, HEAD, HEAD) };
    assert_eq!(activity_time(&same, &agent, &head).as_deref(), Some(HEAD));
    for refused in [
        doc! {},
        doc! { COMPLETED: "damaged" },
        doc! { COMPLETED: clock(39, HEAD, WORKED) },
        doc! { COMPLETED: clock(40, DONE, WORKED) },
        doc! { COMPLETED: clock(40, HEAD, DONE) },
        doc! { COMPLETED: clock(40, HEAD, "yesterday") },
    ] {
        assert_eq!(activity_time(&refused, &agent, &head), None);
    }
    let mut rebuilt = agent.clone();
    rebuilt.conversation.runtime_generation = Some(5);
    assert_eq!(activity_time(&row, &rebuilt, &head), None);
    let mut renamed = agent.clone();
    renamed.conversation.conversation_id = None;
    assert_eq!(activity_time(&row, &renamed, &head), None);
    let mut foreign = head.clone();
    foreign.agent_id = layer2_core::AgentId("agt_other".into());
    assert_eq!(activity_time(&row, &agent, &foreign), None);

    let projected = project_head(&head, Some(WORKED.into()));
    assert_eq!(projected.agent_id, head.agent_id);
    assert_eq!((projected.seq, projected.appended_at.as_str()), (40, HEAD));
    assert_eq!(projected.activity_at.as_deref(), Some(WORKED));
}

#[test]
fn only_the_scheduled_completion_carries_the_clock() {
    let current = restarting();
    let next = ready(&current);
    let previous = completion(40, HEAD);
    let logs = [completion(41, DONE)];
    let row = scheduled(&current);
    let written = |activity_at: &str| {
        Some(doc! {
            "$set": { COMPLETED: clock(41, DONE, activity_at) },
            "$unset": { SCHEDULED: "" },
        })
    };
    let update =
        |row: &Document, next: &Agent, previous: &AgentLogEntry, logs: &[AgentLogEntry]| {
            completed_update(row, &current, next, Some(previous), logs).unwrap()
        };
    assert_eq!(update(&row, &next, &previous, &logs), written(HEAD));
    let mut carried = row.clone();
    carried.insert(COMPLETED, clock(40, HEAD, WORKED));
    assert_eq!(update(&carried, &next, &previous, &logs), written(WORKED));
    carried.insert(COMPLETED, clock(39, HEAD, WORKED));
    assert_eq!(update(&carried, &next, &previous, &logs), written(HEAD));

    assert_eq!(update(&doc! {}, &next, &previous, &logs), None);
    for (field, value) in [
        ("conversation_id", mongodb::bson::Bson::from("another")),
        ("generation", 5_i64.into()),
        ("previous_seq", 39_i64.into()),
        ("fence", 99_i64.into()),
        ("due_at", DONE.into()),
    ] {
        let mut stale = row.clone();
        stale
            .get_document_mut(SCHEDULED)
            .unwrap()
            .insert(field, value);
        assert_eq!(update(&stale, &next, &previous, &logs), None, "{field}");
    }
    let mut held = next.clone();
    held.hydrate_operation_lease(current.operation_lease().cloned());
    assert_eq!(update(&row, &held, &previous, &logs), None);
    assert_eq!(update(&row, &next, &completion(39, HEAD), &logs), None);
    assert_eq!(
        update(&row, &next, &completion(40, "2026-09-05T00:29:00Z"), &logs),
        None
    );
    assert_eq!(
        update(&row, &next, &previous, &[completion(42, DONE)]),
        None
    );
    assert_eq!(update(&row, &next, &previous, &[]), None);
    let twice = [logs[0].clone(), logs[0].clone()];
    assert_eq!(update(&row, &next, &previous, &twice), None);
    assert_eq!(
        completed_update(&row, &current, &next, None, &logs).unwrap(),
        None
    );
}

#[test]
fn pending_work_keeps_the_material_clock_running() {
    let current = restarting();
    let row = scheduled(&current);
    let previous = completion(40, HEAD);
    let logs = [completion(41, DONE)];
    let publishes = |current: &Agent, next: &Agent| {
        completed_update(&row, current, next, Some(&previous), &logs)
            .unwrap()
            .is_some()
    };
    let next = ready(&current);
    assert!(publishes(&current, &next));
    let mut stopping = current.clone();
    stopping.requested_stop_reason = Some(AgentStopReason::Owner);
    assert!(!publishes(&stopping, &next));
    let mut running = next.clone();
    running.conversation.active_turn = Some(1);
    assert!(!publishes(&current, &running));
    let mut finished = current.clone();
    finished.status = AgentStatus::Ready;
    assert!(!publishes(&finished, &next));
}

#[test]
fn every_layer_2_state_keeps_its_name() {
    use cma_core_store::connection_recovery_activity::rules::{
        RecoveryMessage, RecoveryOperation, RecoverySkill,
    };
    use layer2_core::sandbox::{
        AgentOperationDelivery, AgentSkillInstallStatus, FirstMessageDelivery,
    };

    for (stored, name) in [
        (AgentSkillInstallStatus::Pending, "Pending"),
        (AgentSkillInstallStatus::Installed, "Installed"),
        (AgentSkillInstallStatus::Failed, "Failed"),
    ] {
        assert_eq!(format!("{:?}", RecoverySkill::from(stored)), name);
    }
    for (stored, name) in [
        (FirstMessageDelivery::Queued, "Queued"),
        (FirstMessageDelivery::DispatchFenced, "DispatchFenced"),
        (FirstMessageDelivery::WriteConfirmed, "WriteConfirmed"),
        (FirstMessageDelivery::ExecutionObserved, "ExecutionObserved"),
        (FirstMessageDelivery::Completed, "Completed"),
        (FirstMessageDelivery::Failed, "Failed"),
        (FirstMessageDelivery::RecoveryRequired, "RecoveryRequired"),
    ] {
        assert_eq!(format!("{:?}", RecoveryMessage::from(stored)), name);
    }
    for (stored, name) in [
        (AgentOperationDelivery::DispatchFenced, "DispatchFenced"),
        (AgentOperationDelivery::WriteConfirmed, "WriteConfirmed"),
        (
            AgentOperationDelivery::ExecutionObserved,
            "ExecutionObserved",
        ),
        (AgentOperationDelivery::PreWriteFailed, "PreWriteFailed"),
        (AgentOperationDelivery::RecoveryRequired, "RecoveryRequired"),
        (AgentOperationDelivery::RuntimeLost, "RuntimeLost"),
    ] {
        assert_eq!(format!("{:?}", RecoveryOperation::from(stored)), name);
    }
}
