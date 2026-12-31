use super::*;
use cma_core_store::agent_log_reader_rules::legacy_append_fits;
use layer2_core::sandbox::store::MAX_AGENT_LOG_BATCH_SIZE;

fn capacity_allows(
    existing_count: u64,
    existing_bytes: usize,
    pending_count: u64,
    pending_bytes: usize,
    capacity: AppendCapacity,
) -> bool {
    let (existing, pending) = (
        (existing_count, existing_bytes),
        (pending_count, pending_bytes),
    );
    legacy_append_fits(existing, pending, capacity.limits())
}

fn entry(seq: u64) -> RawDocumentBuf {
    RawDocumentBuf::try_from(
        &log_document(&AgentLogEntry {
            agent_id: AgentId("agt_capacity".into()),
            seq,
            appended_at: "2026-09-05T00:00:00Z".into(),
            kind: layer2_core::sandbox::AgentLogKind::Deleted,
        })
        .unwrap(),
    )
    .unwrap()
}

tokio::task_local! { pub(super) static HASH_CALLS: std::cell::Cell<usize>; }

#[test]
fn legacy_agent_log_digests_keep_the_original_framing() {
    let agent = crate::store::agent_log_segments::mongo_tests::fixtures::agent();
    assert_eq!(
        history_identity(&agent),
        [
            0x9a, 0xd7, 0x13, 0xdc, 0x60, 0x13, 0xaf, 0x74, 0xe2, 0x5c, 0x10, 0xef, 0x4d, 0x18,
            0x94, 0x5a, 0xc8, 0xd1, 0xee, 0xb5, 0x3f, 0x9d, 0xad, 0xd9, 0xaf, 0x63, 0x45, 0x2c,
            0xf3, 0x32, 0xa1, 0x4a,
        ]
    );
    assert_eq!(
        hash_raw(&[5, 0, 0, 0, 0]),
        [
            0xbd, 0x57, 0x17, 0x47, 0xbb, 0xb6, 0x4f, 0x95, 0x57, 0x48, 0xc9, 0xb0, 0xdb, 0xfa,
            0xbf, 0x18, 0x58, 0x3a, 0x60, 0x07, 0x87, 0x66, 0xe2, 0x8b, 0x95, 0x25, 0xa5, 0xdc,
            0xb8, 0x55, 0xef, 0x1d,
        ]
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn complete_scan_hashes_only_the_exact_tail_and_visits_every_row() {
    let client = mongodb::Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let db = client.database(&format!("cma_scan_tail_{}", uuid::Uuid::new_v4().simple()));
    let rows = db.collection::<RawDocumentBuf>("agent_log");
    let agent = AgentId("agt_capacity".into());
    let mut session = client.start_session().await.unwrap();
    let mut bytes = 0;
    let mut expected_tail = [0; HASH_BYTES];
    for head in 0..=3 {
        if head > 0 {
            let row = entry(head);
            bytes += row.as_bytes().len();
            expected_tail = hash_raw(row.as_bytes());
            rows.insert_one(row).await.unwrap();
        }
        for raw_batches in [false, true] {
            let mut visited = Vec::new();
            let summary = HASH_CALLS
                .scope(std::cell::Cell::new(0), async {
                    let summary = scan_collection(
                        ScanCaller::Other,
                        &rows.clone_with_type::<Document>(),
                        &agent,
                        head,
                        &mut session,
                        ScanOptions::default().with_raw_batches(raw_batches),
                        |entry| {
                            visited.push(entry.seq);
                            Ok(())
                        },
                    )
                    .await
                    .unwrap();
                    assert_eq!(HASH_CALLS.with(|count| count.get()), usize::from(head > 0));
                    summary
                })
                .await;
            assert_eq!(visited, (1..=head).collect::<Vec<_>>());
            assert_eq!(summary.entry_count, head);
            assert_eq!(summary.encoded_bytes, bytes);
            assert_eq!(summary.head_hash, expected_tail);
        }
    }
    db.drop().await.unwrap();
}

#[test]
fn normal_and_terminal_agent_log_capacity_are_distinct_and_bounded() {
    assert!(capacity_allows(
        NORMAL_AGENT_LOG_ENTRIES - 1,
        NORMAL_AGENT_LOG_BYTES - 1,
        1,
        1,
        AppendCapacity::Normal,
    ));
    assert!(!capacity_allows(
        NORMAL_AGENT_LOG_ENTRIES,
        NORMAL_AGENT_LOG_BYTES,
        1,
        1,
        AppendCapacity::Normal,
    ));
    assert!(capacity_allows(
        NORMAL_AGENT_LOG_ENTRIES,
        NORMAL_AGENT_LOG_BYTES,
        STOP_RESERVE_ENTRIES,
        STOP_RESERVE_BYTES,
        AppendCapacity::StopOrFailure,
    ));
    assert!(!capacity_allows(
        NORMAL_AGENT_LOG_ENTRIES,
        NORMAL_AGENT_LOG_BYTES,
        STOP_RESERVE_ENTRIES + 1,
        STOP_RESERVE_BYTES,
        AppendCapacity::StopOrFailure,
    ));
    assert!(!capacity_allows(
        NORMAL_AGENT_LOG_ENTRIES,
        NORMAL_AGENT_LOG_BYTES,
        STOP_RESERVE_ENTRIES,
        STOP_RESERVE_BYTES + 1,
        AppendCapacity::StopOrFailure,
    ));
    assert!(capacity_allows(
        NORMAL_AGENT_LOG_ENTRIES,
        NORMAL_AGENT_LOG_BYTES,
        STOP_RESERVE_ENTRIES + DELETE_RESERVE_ENTRIES,
        STOP_RESERVE_BYTES + DELETE_RESERVE_BYTES,
        AppendCapacity::Delete,
    ));
    assert!(!capacity_allows(
        NORMAL_AGENT_LOG_ENTRIES,
        NORMAL_AGENT_LOG_BYTES,
        STOP_RESERVE_ENTRIES + DELETE_RESERVE_ENTRIES,
        STOP_RESERVE_BYTES + DELETE_RESERVE_BYTES + 1,
        AppendCapacity::Delete,
    ));
    assert!(!capacity_allows(
        STOP_AGENT_LOG_ENTRIES,
        STOP_AGENT_LOG_BYTES,
        DELETE_RESERVE_ENTRIES + 1,
        DELETE_RESERVE_BYTES,
        AppendCapacity::Delete,
    ));
}

#[test]
fn append_checks_leave_staged_terminal_headroom() {
    let normal_full = LogSummary {
        entry_count: NORMAL_AGENT_LOG_ENTRIES,
        encoded_bytes: NORMAL_AGENT_LOG_BYTES,
        ..Default::default()
    };
    assert_eq!(
        ensure_append_capacity(&normal_full, &[entry(10_001)], AppendCapacity::Normal),
        Err(SandboxStoreError::AgentLogCapacityExceeded)
    );
    assert!(ensure_append_capacity(
        &normal_full,
        &[entry(10_001)],
        AppendCapacity::StopOrFailure,
    )
    .is_ok());
    assert!(ensure_append_capacity(&normal_full, &[], AppendCapacity::Normal).is_ok());

    let stop_full = LogSummary {
        entry_count: STOP_AGENT_LOG_ENTRIES,
        encoded_bytes: STOP_AGENT_LOG_BYTES,
        ..Default::default()
    };
    assert!(ensure_append_capacity(&stop_full, &[entry(10_065)], AppendCapacity::Delete).is_ok());
    assert_eq!(
        ensure_append_capacity(&stop_full, &[entry(10_065)], AppendCapacity::StopOrFailure,),
        Err(SandboxStoreError::AgentLogCapacityExceeded)
    );
}

#[test]
fn atomic_append_batches_are_bounded_before_materialization() {
    assert!(ensure_append_batch_size(0).is_ok());
    assert!(ensure_append_batch_size(MAX_AGENT_LOG_BATCH_SIZE).is_ok());
    assert_eq!(
        ensure_append_batch_size(MAX_AGENT_LOG_BATCH_SIZE + 1),
        Err(SandboxStoreError::AgentLogCapacityExceeded)
    );
}
