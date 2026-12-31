use super::agent_log_legacy_proof::{agent_at, UnansweredStore};
use cma_core_store::agent_log_transcript::{
    is_transcript_entry, read_transcript_log, rules::*, selected_transcript, validate_selected,
};
use layer2_core::sandbox::{store::SandboxStoreError, AgentLogEntry, AgentLogKind};

#[tokio::test]
async fn a_legacy_transcript_needs_its_own_ordered_rows() {
    let row = |sequence, previous, kind| transcript_row("agt", "agt", sequence, previous, 9, kind);
    assert!(row(1, None, TranscriptRow::Created) && row(4, Some(3), TranscriptRow::Content));
    assert!(!row(0, None, TranscriptRow::Created) && !row(3, Some(3), TranscriptRow::Content));
    assert!(!row(10, Some(3), TranscriptRow::Content) && !row(4, Some(3), TranscriptRow::Other));
    assert!(!transcript_row(
        "agt",
        "other",
        1,
        None,
        9,
        TranscriptRow::Created
    ));
    let opens = |first, conversation, opened| transcript_opens(first, conversation, || opened);
    assert!(opens(Some((1, TranscriptRow::Created)), false, false));
    assert!(opens(Some((1, TranscriptRow::Created)), true, true));
    assert!(!opens(Some((1, TranscriptRow::Created)), true, false));
    assert!(!opens(Some((2, TranscriptRow::Created)), false, true));
    assert!(!opens(Some((1, TranscriptRow::Content)), false, true) && !opens(None, false, true));
    assert!(falls_back(RowRefusal::Corrupt, false) && falls_back(RowRefusal::Conflict, true));
    assert!(falls_back(RowRefusal::Exceeded, true) && !falls_back(RowRefusal::Exceeded, false));
    assert!(!falls_back(RowRefusal::Other, true));

    let mut agent = agent_at(4);
    agent.conversation.conversation_id = None;
    let entry = |seq, kind| AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: "2026-12-31T00:00:00Z".into(),
        kind,
    };
    let created = AgentLogKind::Created {
        workspace_id: agent.workspace_id.clone(),
        worktree_id: agent.creation_worktree_id().clone(),
    };
    let message = AgentLogKind::AgentMessage {
        content: "answer".into(),
    };
    assert!(is_transcript_entry(&created) && is_transcript_entry(&message));
    let log = vec![entry(1, created), entry(2, message.clone())];
    assert_eq!(validate_selected(&agent, log.clone()), Some(log.clone()));
    assert_eq!(validate_selected(&agent, vec![entry(1, message)]), None);
    assert_eq!(
        selected_transcript(&agent, Ok(Some(log.clone()))),
        Ok(Some(log.clone()))
    );
    let mut opened = agent.clone();
    opened.conversation.conversation_id = Some("conversation".into());
    assert_eq!(selected_transcript(&opened, Ok(Some(log))), Ok(None));
    for (error, falls_back) in [
        (SandboxStoreError::Corrupt("row".into()), true),
        (SandboxStoreError::SequenceConflict, true),
        (SandboxStoreError::AgentLogCapacityExceeded, true),
        (SandboxStoreError::Unavailable("read".into()), false),
    ] {
        let expected = if falls_back {
            Ok(None)
        } else {
            Err(error.clone())
        };
        assert_eq!(selected_transcript(&agent, Err(error)), expected);
    }

    let store = UnansweredStore::new(true).await;
    let read = read_transcript_log(&store, &agent).await;
    assert!(matches!(read, Err(SandboxStoreError::Unavailable(_))));
}
