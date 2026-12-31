use super::agent_log_legacy_proof::{agent_at, checkpoint, UnansweredStore};
use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_segments::{
        log_store::SegmentLogStore, writer_plan::AppendCapacity, TransactionLogError,
    },
    agent_log_storage::{
        legacy_append::{rules::*, *},
        metadata::{hash_raw, history_identity},
        parse_integrity,
        summary::LogSummary,
        INTEGRITY_FIELD,
    },
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind};
use mongodb::bson::{doc, Document, RawDocumentBuf};

fn summary(entries: u64, bytes: usize) -> LogSummary {
    LogSummary {
        entry_count: entries,
        encoded_bytes: bytes,
        head_hash: [7; 32],
        ..Default::default()
    }
}

fn deleted(agent: &Agent, seq: u64) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: "2026-12-31T00:00:00Z".into(),
        kind: AgentLogKind::Deleted,
    }
}

fn stored(agent: &Agent, through: u64) -> Document {
    let proof = integrity_document(
        agent,
        &summary(4, 40),
        agent.revision,
        checkpoint(agent, through, true),
    );
    doc! { INTEGRITY_FIELD: proof.unwrap() }
}

#[test]
fn an_append_keeps_its_proof_rows_and_room() {
    let agent = agent_at(4);
    let mut next = agent.clone();
    next.revision += 1;
    let carry = |row: &Document, next: &Agent| {
        let mut fields = Document::new();
        carry_integrity_for_revision(row, &agent, next, &mut fields).map(|()| {
            parse_integrity(&fields)
                .unwrap()
                .map(|proof| proof.bound_agent_revision)
        })
    };
    let kept = carry(&stored(&agent, 4), &next);
    assert_eq!(kept, Ok(Some(next.revision)));
    assert_eq!(carry(&doc! {}, &next), Ok(None));
    assert_eq!(carry(&stored(&agent, 3), &next), Ok(None));
    let damaged = doc! { INTEGRITY_FIELD: "damaged" };
    assert!(matches!(
        carry(&damaged, &next),
        Err(SandboxStoreError::Corrupt(_))
    ));
    let mut moved = next.clone();
    moved.conversation.last_seq = 5;
    assert_eq!(
        carry(&damaged, &moved),
        Ok(None),
        "a moved head stays unread"
    );
    let mut spoken = next.clone();
    spoken.conversation.active_turn = Some(3);
    assert_eq!(carry(&stored(&agent, 4), &spoken), Ok(None));
    let mut reused = next.clone();
    reused.created_at = "2026-12-30T00:00:00Z".into();
    assert_ne!(history_identity(&reused), history_identity(&agent));
    assert_eq!(carry(&stored(&agent, 4), &reused), Ok(None));

    let append = |rows: &[AgentLogEntry], through| {
        let capacity = AppendCapacity::Normal;
        prepare_append(
            &agent,
            &summary(4, 40),
            rows,
            9,
            checkpoint(&agent, through, true),
            capacity,
        )
    };
    let rows = [deleted(&agent, 5), deleted(&agent, 6)];
    let prepared = append(&rows, 6).unwrap();
    let raw = |row| RawDocumentBuf::try_from(&log_document(row).unwrap()).unwrap();
    assert_eq!(prepared.documents, rows.each_ref().map(raw));
    let row = doc! { INTEGRITY_FIELD: prepared.integrity };
    let proof = parse_integrity(&row).unwrap().unwrap();
    let bytes: usize = rows.iter().map(|row| raw(row).as_bytes().len()).sum();
    assert_eq!((proof.head_seq, proof.entry_count), (6, 6));
    assert_eq!(proof.encoded_bytes, 40 + bytes);
    assert_eq!(proof.head_hash, hash_raw(raw(&rows[1]).as_bytes()));
    assert_eq!(proof.bound_agent_revision, 9);
    let error = |result: Result<PreparedAppend, SandboxStoreError>| result.err().unwrap();
    assert!(matches!(
        error(append(&rows, 5)),
        SandboxStoreError::Corrupt(_)
    ));
    for gap in [[deleted(&agent, 6)], [deleted(&agent, 4)]] {
        assert_eq!(error(append(&gap, 6)), SandboxStoreError::SequenceConflict);
    }
    let mut foreign = agent.clone();
    foreign.id = layer2_core::ids::AgentId("another-agent".into());
    assert_eq!(
        error(append(&[deleted(&foreign, 5)], 5)),
        SandboxStoreError::SequenceConflict
    );

    let (entries, bytes) = AppendCapacity::Normal.limits();
    let room = |entries, bytes| {
        ensure_append_capacity(
            &summary(entries, bytes),
            &[raw(&rows[0])],
            AppendCapacity::Normal,
        )
    };
    let size = raw(&rows[0]).as_bytes().len();
    assert!(room(entries - 1, bytes - size).is_ok());
    for (entries, bytes) in [(entries, bytes - size), (entries - 1, bytes - size + 1)] {
        let refused = room(entries, bytes);
        assert_eq!(refused, Err(SandboxStoreError::AgentLogCapacityExceeded));
    }
    assert!(ensure_append_capacity(&summary(entries, bytes), &[], AppendCapacity::Normal).is_ok());
    assert!(ensure_reopen_capacity(&summary(entries - 64, bytes - 512 * 1024)).is_ok());
    assert!(ensure_reopen_capacity_for(entries - 63, bytes - 512 * 1024).is_err());
    assert!(ensure_reopen_capacity_for(entries - 64, bytes - 512 * 1024 + 1).is_err());

    assert_eq!(charge_append(60, 40, 40), RowCharge::Charged(100));
    assert_eq!(charge_append(usize::MAX, 41, 40), RowCharge::Oversized);
    assert_eq!(charge_append(usize::MAX, 1, 40), RowCharge::Overflow);
    assert_eq!(append_tip(u64::MAX, 1, 0), AppendTip::Overflow);
    assert!(!append_row("agent", "agent", u64::MAX, u64::MAX, 0));
    assert_eq!(append_digest(None::<&u8>, 3, |row| *row), 3);
    let empty = empty_summary();
    assert_eq!((empty.entry_count, empty.encoded_bytes), (0, 0));
}

#[tokio::test]
async fn a_head_without_a_current_proof_has_no_summary() {
    let store = UnansweredStore::new(true).await;
    let mut session = store.client().start_session().await.unwrap();
    let agent = agent_at(4);
    let read = trusted_summary_at_head(&store, &agent, &doc! {}, &mut session).await;
    assert!(matches!(read, Ok(None)));
    let empty = agent_at(0);
    let audited = audit_checkpoint(&store, &empty, &[], &mut session).await;
    assert!(!matches!(audited, Err(TransactionLogError::Domain(_))));
}

#[test]
fn an_integrity_record_keeps_every_measured_field() {
    let agent = agent_at(4);
    let semantic = checkpoint(&agent, 3, true);
    let measured = LogSummary {
        semantic: Some(checkpoint(&agent, 1, true)),
        ..summary(4, 40)
    };
    let proof = integrity_document(&agent, &measured, 9, semantic.clone()).unwrap();
    let record = parse_integrity(&doc! { INTEGRITY_FIELD: proof }).unwrap();
    let record = record.expect("a stored record");
    assert_eq!((record.head_seq, record.entry_count), (4, 4));
    assert_eq!((record.encoded_bytes, record.head_hash), (40, [7; 32]));
    assert_eq!(record.bound_agent_revision, 9);
    assert_eq!(record.history_identity, history_identity(&agent));
    assert_eq!(
        record.semantic, semantic,
        "the caller's checkpoint is stored"
    );
}
