use super::*;
use crate::store::agent_log_segments::mongo_tests::fixtures;
use cma_core_store::agent_log_storage::inactivity::validate_tip;

#[test]
fn projected_inactivity_log_evidence_requires_supported_version() {
    for version in [
        None,
        Some(Bson::Int64(2)),
        Some(Bson::String("1".into())),
        Some(Bson::Array(vec![Bson::Int64(1)])),
        Some(Bson::Double(1.0)),
        Some(Bson::Null),
    ] {
        let mut row = doc! { "seq": 7_i64, "bytes": 64_i64 };
        if let Some(version) = version {
            row.insert("document_schema_version", version);
        }
        assert!(matches!(
            row_bytes(&row, MAX_AGENT_LOG_DOCUMENT_BYTES),
            Err(SandboxStoreError::Corrupt(_))
        ));
        assert!(matches!(
            validate_tip(Some(&row), 7),
            Err(SandboxStoreError::Corrupt(_))
        ));
    }

    let mut row = doc! { "seq": 7_i64, "bytes": 64_i64 };
    for version in [Bson::Int32(1), Bson::Int64(1)] {
        row.insert("document_schema_version", version);
        assert_eq!(row_bytes(&row, MAX_AGENT_LOG_DOCUMENT_BYTES).unwrap(), 64);
        assert!(validate_tip(Some(&row), 7).is_ok());
    }
    assert!(matches!(
        validate_tip(None, 7),
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert!(matches!(
        validate_tip(Some(&row), 8),
        Err(SandboxStoreError::Corrupt(_))
    ));
}

#[test]
fn projected_inactivity_log_evidence_keeps_signed_bson_widths() {
    let mut row = doc! {
        "document_schema_version": 1_i64,
        "seq": 7_i32,
        "bytes": 1_i64,
    };
    assert_eq!(sequence(&row), Some(7));
    assert_eq!(validate_tip(Some(&row), 7), Ok(()));
    assert_eq!(row_bytes(&row, MAX_AGENT_LOG_DOCUMENT_BYTES), Ok(1));

    row.insert("bytes", 1_i32);
    assert_eq!(
        row_bytes(&row, MAX_AGENT_LOG_DOCUMENT_BYTES),
        Err(invalid())
    );
    row.insert("bytes", 0_i64);
    assert_eq!(
        row_bytes(&row, MAX_AGENT_LOG_DOCUMENT_BYTES),
        Err(invalid())
    );

    row.insert("seq", -1_i64);
    assert_eq!(sequence(&row), None);
    assert_eq!(validate_tip(Some(&row), 0), Err(invalid()));
    row.insert("seq", 0_i64);
    assert_eq!(validate_tip(Some(&row), 0), Ok(()));
    row.insert("seq", 0.0);
    assert_eq!(validate_tip(Some(&row), 0), Err(invalid()));
}

#[test]
fn inactive_legacy_progress_stores_original_fields_and_limits() {
    let mut agent = fixtures::agent();
    agent.revision = 17;
    agent.conversation.last_seq = 3;
    let progress = start_progress(&agent, None);
    let lineage = history_identity(&agent).map(i32::from).to_vec();
    assert_eq!(
        encode_progress(&progress).unwrap(),
        doc! {
            "revision": 17_i64, "head": 3_i64, "lineage": lineage,
            "through": 0_i64, "bytes": 0_i64, "tail_hash": vec![0_i32; 32],
            "state": "pending", "integrity": Bson::Null,
        },
    );

    let mut row = doc! { "document_schema_version": 1_i64, "bytes": 16_777_216_i64 };
    assert_eq!(
        row_bytes(&row, MAX_AGENT_LOG_DOCUMENT_BYTES).unwrap(),
        16_777_216
    );
    row.insert("bytes", 16_777_217_i64);
    assert_eq!(
        row_bytes(&row, MAX_AGENT_LOG_DOCUMENT_BYTES),
        Err(invalid())
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn projected_inactivity_log_reads_refuse_unsupported_rows() {
    let (client, name) = fixtures::database("inactivity").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut agent = fixtures::agent();
    agent.conversation.last_seq = 2;
    store
        .agent_log
        .insert_many([
            doc! { "_id": log_id(&agent.id, 1), "agent_id": agent.id.as_str(), "seq": 1_i64,
            "document_schema_version": [1_i64] },
            doc! { "_id": log_id(&agent.id, 2), "agent_id": agent.id.as_str(), "seq": 2_i64,
            "document_schema_version": 1_i32 },
        ])
        .await
        .unwrap();
    let mut session = client.start_session().await.unwrap();

    require_tip(
        &store.agent_log,
        agent.id.as_str(),
        agent.conversation.last_seq,
        &mut session,
    )
    .await
    .unwrap();
    point_size(store.logs(), &agent, 2, &mut session)
        .await
        .unwrap();
    assert!(matches!(
        page_sizes(store.logs(), &agent, None, &mut session).await,
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    assert!(matches!(
        point_size(store.logs(), &agent, 1, &mut session).await,
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
    ));

    store
        .agent_log
        .update_one(
            doc! { "_id": log_id(&agent.id, 2) },
            doc! { "$set": { "document_schema_version": 2_i64 } },
        )
        .await
        .unwrap();
    assert!(matches!(
        require_tip(
            &store.agent_log,
            agent.id.as_str(),
            agent.conversation.last_seq,
            &mut session,
        )
        .await,
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    client.database(&name).drop().await.unwrap();
}
