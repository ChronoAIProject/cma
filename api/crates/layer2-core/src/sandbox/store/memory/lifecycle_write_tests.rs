use super::*;
use crate::sandbox::lifecycle_test_support::{agent, NOW};
use crate::sandbox::store::AgentMessageCheckpoint;
use crate::sandbox::AgentUpdateOutcome;

#[test]
fn staged_agent_write_refuses_stale_revision_and_keeps_log_order() {
    let store = InMemorySandboxStore::default();
    let mut candidate = store.lock().clone();
    let mut previous = agent("agt_pause_restore", "conversation", 0);
    previous.revision = 7;
    previous.status = AgentStatus::Paused;
    let id = previous.id.clone();
    let mut next = previous.clone();
    next.status = AgentStatus::Ready;
    next.revision = 8;
    next.conversation.last_seq = 2;
    let logs = vec![
        AgentLogKind::StatusChanged {
            from: AgentStatus::Paused,
            to: AgentStatus::Ready,
        },
        AgentLogKind::ConversationGap { frames: 1 },
    ];
    let change = SandboxLifecycleAgentMutation {
        expected_revision: 7,
        agent: next.clone(),
        logs: logs.clone(),
    };

    assert_eq!(
        write_lifecycle_agent(&mut candidate, change.clone(), NOW),
        Err(SandboxStoreError::NotFound),
    );
    assert!(!candidate.agent_logs.contains_key(&id));

    let mut newer = previous.clone();
    newer.revision = 8;
    candidate.agents.insert(id.clone(), newer.clone());
    assert_eq!(
        write_lifecycle_agent(&mut candidate, change.clone(), NOW),
        Err(SandboxStoreError::Conflict),
    );
    assert_eq!(candidate.agents.get(&id), Some(&newer));
    assert!(!candidate.agent_logs.contains_key(&id));

    candidate.agents.insert(id.clone(), previous);
    let checkpoint = AgentMessageCheckpoint {
        version: 1,
        update_id: "00000000-0000-0000-0000-000000000010".into(),
        update_fingerprint: "a".repeat(64),
        native_conversation_id: "conversation".into(),
        runtime_generation: 4,
        active_turn: None,
        after_seq: 0,
        assembly: Default::default(),
        outcome: AgentUpdateOutcome {
            appended: Vec::new(),
            turn_closed: false,
        },
        output: None,
    };
    candidate
        .agent_message_checkpoints
        .insert(id.clone(), checkpoint.clone());
    assert_eq!(write_lifecycle_agent(&mut candidate, change, NOW), Ok(()));
    let mut advanced = checkpoint;
    advanced.after_seq = 2;
    assert_eq!(
        candidate.agent_message_checkpoints.get(&id),
        Some(&advanced)
    );
    assert_eq!(candidate.agents.get(&id), Some(&next));
    let entries = &candidate.agent_logs[&id];
    assert_eq!(entries.len(), 2);
    for (index, (entry, kind)) in entries.iter().zip(&logs).enumerate() {
        assert_eq!(entry.agent_id, id);
        assert_eq!(entry.seq, index as u64 + 1);
        assert_eq!(entry.appended_at, NOW);
        assert_eq!(&entry.kind, kind);
    }

    let mut empty = store.lock().clone();
    empty.agents.insert(id.clone(), next.clone());
    let mut logless = next;
    logless.revision = 9;
    let no_events = SandboxLifecycleAgentMutation {
        expected_revision: 8,
        agent: logless.clone(),
        logs: Vec::new(),
    };
    assert_eq!(write_lifecycle_agent(&mut empty, no_events, NOW), Ok(()));
    assert_eq!(empty.agents.get(&id), Some(&logless));
    assert!(!empty.agent_logs.contains_key(&id));

    empty.agent_logs.insert(
        id.clone(),
        vec![AgentLogEntry {
            agent_id: id.clone(),
            seq: 7,
            appended_at: NOW.into(),
            kind: logs[0].clone(),
        }],
    );
    append_lifecycle_agent_logs(&mut empty, &id, NOW, &logs[1..]).unwrap();
    assert_eq!(empty.agent_logs[&id][1].seq, 2);
    assert_eq!(empty.agent_logs[&id][1].kind, logs[1]);
}
