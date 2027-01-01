use cma_core_store::agent_log_segments::{
    writer_plan::{
        batch::{append, stamp, Assembly, AssemblyError, SourceRow},
        plan,
        preflight::PublicationBinding,
        AppendCapacity, EncodedBatch, RolloverPermission, SourceFormat,
    },
    Head, MIGRATION, READER,
};
use layer2_core::{
    ids::AgentId,
    sandbox::{store::SandboxStoreError, AgentLogEntry, AgentLogKind},
};
use mongodb::bson::{spec::BinarySubtype, Binary};
use std::cell::RefCell;

#[test]
fn batch_stamp_uses_the_observed_rows_bytes_and_head() {
    let head = PublicationBinding {
        agent: "agt_one",
        incarnation: "retained",
        last_seq: 71,
    };
    let full = stamp(head, 64, 16_384).unwrap();
    assert_eq!((full.row_count, full.encoded_bytes), (64, 16_384));
    assert_eq!(
        (
            full.binding.agent,
            full.binding.incarnation,
            full.binding.last_seq
        ),
        ("agt_one", "retained", 71)
    );
    let empty = stamp(head, 0, 0).unwrap();
    assert_eq!((empty.row_count, empty.encoded_bytes), (0, 0));
    assert!(stamp(head, 65, 16_385).is_none());
}

#[test]
fn assembly_appends_only_the_constructed_row_from_the_measured_bytes() {
    let head = PublicationBinding {
        agent: "agt_assembly",
        incarnation: "retained",
        last_seq: 5,
    };
    let source = SourceRow {
        agent: head.agent,
        sequence: 7,
        created: false,
    };
    let mut batch = Assembly {
        rows: vec![5u8],
        encoded_bytes: 9,
    };
    let calls = RefCell::new(Vec::new());

    let wrong = SourceRow {
        agent: "agt_other",
        ..source
    };
    assert_eq!(
        append(
            &mut batch,
            head,
            wrong,
            || {
                calls.borrow_mut().push("encode");
                Err::<Vec<u8>, _>("encoder")
            },
            |_| {
                calls.borrow_mut().push("construct");
                Ok(77)
            },
        ),
        Err(AssemblyError::RowIdentity)
    );
    assert!(calls.borrow().is_empty());

    assert_eq!(
        append(
            &mut batch,
            head,
            source,
            || {
                calls.borrow_mut().push("encode");
                Ok(vec![9, 1])
            },
            |bytes| {
                calls.borrow_mut().push("construct");
                assert_eq!(bytes, [9, 1]);
                Err("raw")
            },
        ),
        Err(AssemblyError::Encode("raw"))
    );
    assert_eq!((*calls.borrow()).as_slice(), ["encode", "construct"]);
    assert_eq!(batch.rows, [5]);
    assert_eq!(batch.encoded_bytes, 9);

    calls.borrow_mut().clear();
    assert_eq!(
        append(
            &mut batch,
            head,
            source,
            || {
                calls.borrow_mut().push("encode");
                Ok(vec![9, 1])
            },
            |bytes| {
                calls.borrow_mut().push("construct");
                assert_eq!(bytes, [9, 1]);
                Ok::<_, &str>(77)
            },
        ),
        Ok(())
    );
    assert_eq!((*calls.borrow()).as_slice(), ["encode", "construct"]);
    assert_eq!(batch.rows, [5, 77]);
    assert_eq!(batch.encoded_bytes, 11);

    calls.borrow_mut().clear();
    assert_eq!(
        append(
            &mut batch,
            head,
            SourceRow {
                sequence: 8,
                ..source
            },
            || {
                calls.borrow_mut().push("encode");
                Ok(vec![0; 16_777_217])
            },
            |_| {
                calls.borrow_mut().push("construct");
                Ok::<_, &str>(91)
            },
        ),
        Err(AssemblyError::Capacity)
    );
    assert_eq!((*calls.borrow()).as_slice(), ["encode"]);
    assert_eq!(batch.rows, [5, 77]);
    assert_eq!(batch.encoded_bytes, 11);
}

#[test]
fn a_failed_later_row_cannot_return_a_partial_batch() {
    let head = Head {
        agent_id: "agt_one".into(),
        format_version: 1,
        incarnation: "0".repeat(64),
        revision: 1,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: 1,
        active_count: 1,
        active_bytes: 100,
        previous_seal: None,
        lifetime_count: 1,
        lifetime_bytes: 100,
        projection_format: 1,
        evidence_generation: "initial".into(),
        projection_through: 1,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    };
    let mut entries = [2, 4].map(|seq| AgentLogEntry {
        agent_id: AgentId(head.agent_id.clone()),
        seq,
        appended_at: "2026-11-05T00:00:00Z".into(),
        kind: AgentLogKind::AgentMessage {
            content: "fixture".into(),
        },
    });
    assert!(matches!(
        EncodedBatch::for_turn(&head, &entries, None),
        Err(SandboxStoreError::SequenceConflict)
    ));

    entries[1].seq = 3;
    let batch = EncodedBatch::for_turn(&head, &entries, None).unwrap();
    let rows = batch.rows();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].get_i64("seq").unwrap(), 2);
    assert_eq!(rows[1].get_i64("seq").unwrap(), 3);
    let bytes = (rows[0].as_bytes().len() + rows[1].as_bytes().len()) as i64;
    let next = plan(
        &head,
        Binary {
            subtype: BinarySubtype::Generic,
            bytes: vec![0; 32],
        },
        &batch,
        AppendCapacity::Normal,
        RolloverPermission::Normal,
        SourceFormat::Segmented,
        "writer-batch",
    )
    .unwrap();
    assert_eq!(next.head.last_seq, 3);
    assert_eq!(next.head.active_bytes, 100 + bytes);
    assert!(next.seal.is_none());
}
