//! What one retry of a Stop or Delete writes, with real Agents, entries and checkpoints.
use super::{
    attachment_witness::checkpoint,
    control_retry::{entry, lease, refused, stopping},
};
use cma_core_store::{
    agent_control_retry::{
        record::{encode_retry_pending, retry_publication_fields},
        RETRY_FIELD,
    },
    agent_log_codec::log_document,
    agent_log_segments::publication::result_digest,
    conversation_checkpoint_storage::FIELD,
    sandbox_storage::agent_records::agent_replacement_fields,
};
use cma_kit_mongo::record_bson;
use layer2_core::sandbox::{
    lifecycle::MajorOpKind, store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind,
};
use mongodb::bson::{doc, Bson, Document};

const READY: &str = "2026-12-31T00:02:00Z";

fn at(mut entry: AgentLogEntry, seq: u64) -> AgentLogEntry {
    entry.seq = seq;
    entry
}

#[test]
fn the_new_entries_keep_their_turn() {
    let agent = stopping();
    let failed = refused(&agent, &lease(MajorOpKind::StopAgent), "class");
    let ended = entry(&agent, AgentLogKind::TurnInterrupted { turn_sequence: 3 });
    let logs = [at(failed.clone(), 4), at(ended, 5), at(failed, 6)];
    let encoded = |agent: &Agent| -> Vec<Document> {
        let rows = encode_retry_pending(agent, &logs).unwrap();
        rows.iter()
            .map(|row| Document::try_from(row).unwrap())
            .collect()
    };
    let plain: Vec<_> = logs
        .iter()
        .map(|entry| log_document(entry).unwrap())
        .collect();
    assert_eq!(encoded(&agent), plain);
    // Inside a turn each entry carries its place, and the end of the turn is the last one.
    let mut working = agent.clone();
    working.conversation.active_turn = Some(3);
    let mut expected = plain;
    expected[0].extend(doc! {"turn_id": "3", "seq_no": 2_i64});
    expected[1].extend(doc! {"turn_id": "3", "seq_no": 3_i64});
    assert_eq!(encoded(&working), expected);
    // An entry before the start of its turn has no place in it.
    working.conversation.active_turn = Some(5);
    assert!(matches!(
        encode_retry_pending(&working, &logs),
        Err(SandboxStoreError::SequenceConflict)
    ));
    assert_eq!(encode_retry_pending(&working, &[]).unwrap(), Vec::new());

    // Two distinct refusals expose which entry was visited first.
    let impossible_turn = logs[0].clone();
    let overflow = at(logs[2].clone(), u64::MAX);
    let conflict_first = [impossible_turn.clone(), overflow.clone()];
    assert!(matches!(
        encode_retry_pending(&working, &conflict_first),
        Err(SandboxStoreError::SequenceConflict)
    ));
    let overflow_first = [overflow, impossible_turn];
    assert!(matches!(
        encode_retry_pending(&working, &overflow_first),
        Err(SandboxStoreError::Corrupt(text)) if text.contains("agent log sequence")
    ));
}

#[test]
fn a_retry_names_the_end_of_its_log() {
    let agent = stopping();
    let held = lease(MajorOpKind::StopAgent);
    let observed = refused(&agent, &held, "earlier");
    let written = [
        at(refused(&agent, &held, "first"), 4),
        at(refused(&agent, &held, "last"), 5),
    ];
    let mut next = agent.clone();
    next.revision = 6;
    next.work.attempts = 2;
    next.work.ready_at = READY.into();
    let digest = |entry: Option<&AgentLogEntry>| {
        entry.map(|entry| Bson::Binary(result_digest(entry).unwrap()))
    };
    let carried = record_bson(&checkpoint(None)).unwrap();
    for (tail, logs, end, last) in [
        (Some(&observed), &written[..], Some(&written[1]), 5),
        (Some(&observed), &[][..], Some(&observed), 3),
        (None, &written[..1], Some(&written[0]), 4),
        (None, &[][..], None, 3),
    ] {
        next.conversation.last_seq = last;
        for row in [doc! {}, doc! {FIELD: carried.clone()}] {
            let (receipt, fields, position) =
                retry_publication_fields(&agent, &next, &held, &row, tail, logs, "class").unwrap();
            let expected = doc! {
                "operation_id": "1", "originating_fence": 3_i64, "write_fence": 3_i64,
                "revision": 6_i64, "tail_seq": 3_i64, "tail_digest": digest(tail),
                "failure_class": "class", "published_tail_seq": last as i64,
                "published_tail_digest": digest(end), "attempts": 2_i64, "ready_at": READY,
            };
            assert_eq!((&receipt, position), (&expected, last as i64));
            let mut written = agent_replacement_fields(&next).unwrap();
            written.insert(RETRY_FIELD, expected);
            if let Some(carried) = row.get(FIELD) {
                written.insert(FIELD, carried.clone());
            }
            assert_eq!(fields, written);
        }
    }
    next.conversation.last_seq = u64::MAX;
    let refused = retry_publication_fields(&agent, &next, &held, &doc! {}, None, &[], "class");
    assert!(matches!(refused, Err(SandboxStoreError::Corrupt(_))));
}
