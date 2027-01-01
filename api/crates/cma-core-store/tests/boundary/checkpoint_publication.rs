use cma_core_store::{
    agent_log_segments::TransactionLogError,
    checkpoint_objects::retention::RetentionError,
    checkpoint_publication::{
        checkpoint_document, checkpoint_id, checkpoint_indexes, publication_matches,
        publish::{checkpoint_prune_filter, evicted_archives, failed_before_commit, PublishError},
        read_checkpoint,
        rules::{
            checkpoint_archives_evicted, checkpoint_attempt_next, checkpoint_publication_confirmed,
            checkpoint_refusal_answer, checkpoint_refusal_compared, checkpoint_schema_known,
            CheckpointAttemptEnd, CheckpointAttemptNext, HeldArchive,
        },
        PublicationReceipt,
    },
    lifecycle_execution::agents::LifecycleLoadError,
    sandbox_storage::event_append::EventAppendError,
    work_publication::FenceError,
};
use cma_kit_mongo::transactions::CommitResolution;
use layer2_core::{
    ids::AgentId,
    sandbox::{
        store::SandboxStoreError, SandboxCheckpointConversation, SandboxCheckpointHistory,
        SandboxCheckpointRef,
    },
    SandboxId,
};
use layer3_adapter::{CheckpointReceipt, ConversationSnapshot, WriterState};
use mongodb::{
    bson::{doc, Bson, Document},
    error::Error,
};

fn checkpoint(epoch: u64) -> SandboxCheckpointRef {
    SandboxCheckpointRef::seal(
        &CheckpointReceipt {
            epoch,
            object_reference: "objects/checkpoint".into(),
            sha256: "a".repeat(64),
            writers: WriterState::Held,
        },
        &[],
        "2026-09-05T00:00:00Z",
    )
    .unwrap()
}

#[test]
fn the_stored_shape_of_a_checkpoint_is_unchanged() {
    let id = SandboxId("sbx_one".into());
    assert_eq!(checkpoint_id(&id, 4), "sbx_one:00000000000000000004");
    let row = checkpoint_document(&id, 4, &checkpoint(1)).unwrap();
    assert_eq!(
        row.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "_id",
            "document_schema_version",
            "sandbox_id",
            "sandbox_revision",
            "sealed_at",
            "record"
        ]
    );
    assert_eq!(row.get_str("_id").unwrap(), checkpoint_id(&id, 4));
    assert_eq!(read_checkpoint(row).unwrap().record, checkpoint(1));
    assert!(matches!(
        checkpoint_document(&id, u64::MAX, &checkpoint(1)),
        Err(SandboxStoreError::Corrupt(_))
    ));
}

#[test]
fn only_the_known_schema_is_read() {
    let id = SandboxId("sbx_one".into());
    let row = checkpoint_document(&id, 4, &checkpoint(1)).unwrap();
    for version in [0_i64, 2] {
        assert!(!checkpoint_schema_known(version));
        let mut changed = row.clone();
        changed.insert("document_schema_version", version);
        assert_eq!(
            read_checkpoint(changed).unwrap_err(),
            SandboxStoreError::Corrupt(format!("unsupported checkpoint schema version {version}"))
        );
    }
    assert!(checkpoint_schema_known(1));
}

#[test]
fn only_both_own_rows_confirm_a_publication() {
    assert!(checkpoint_publication_confirmed(true, Some(true)));
    assert!(!checkpoint_publication_confirmed(false, Some(true)));
    assert!(!checkpoint_publication_confirmed(true, Some(false)));
    assert!(!checkpoint_publication_confirmed(true, None));

    let receipt = PublicationReceipt {
        sandbox: super::legacy_receipts::sandbox("sbx_one"),
        checkpoint: checkpoint(1),
    };
    let stored = |epoch| {
        let row = checkpoint_document(
            &receipt.sandbox.id,
            receipt.sandbox.revision,
            &checkpoint(epoch),
        )
        .unwrap();
        read_checkpoint(row).unwrap()
    };
    let own = receipt.sandbox.clone();
    let mut renamed = own.clone();
    renamed.name = "another".into();
    assert!(publication_matches(&receipt, Some(&own), Some(&stored(1))));
    assert!(!publication_matches(&receipt, None, Some(&stored(1))));
    assert!(!publication_matches(
        &receipt,
        Some(&renamed),
        Some(&stored(1))
    ));
    assert!(!publication_matches(&receipt, Some(&own), Some(&stored(2))));
    assert!(!publication_matches(&receipt, Some(&own), None));

    let row = checkpoint_document(&own.id, own.revision, &receipt.checkpoint).unwrap();
    for (field, disagreement) in [
        ("_id", Bson::from(checkpoint_id(&own.id, own.revision + 1))),
        ("sandbox_id", Bson::from("sbx_other")),
        ("sandbox_revision", Bson::from(2_i64)),
        ("sealed_at", Bson::from("2026-09-05T00:00:01Z")),
    ] {
        let mut changed = row.clone();
        changed.insert(field, disagreement);
        let stored = read_checkpoint(changed).unwrap();
        assert!(
            !publication_matches(&receipt, Some(&own), Some(&stored)),
            "{field}"
        );
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable MongoDB"]
async fn pruning_requires_the_owned_checkpoint_key_and_epoch() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB URI");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!(
        "cma_checkpoint_prune_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let rows = db.collection::<Document>("checkpoints");
    let id = SandboxId("sbx_one".into());
    let filter = checkpoint_prune_filter(&id, vec![2, 3]);
    let exact = checkpoint_document(&id, 1, &checkpoint(1)).unwrap();
    let changed = |key: &str, value: Bson| {
        let mut row = exact.clone();
        row.insert(key, value);
        row
    };
    let mut missing_epoch = exact.clone();
    missing_epoch
        .get_document_mut("record")
        .unwrap()
        .remove("epoch");
    let mut epoch_array = exact.clone();
    epoch_array
        .get_document_mut("record")
        .unwrap()
        .insert("epoch", vec![1_i64]);
    let mut zero_epoch = exact.clone();
    zero_epoch
        .get_document_mut("record")
        .unwrap()
        .insert("epoch", 0_i64);
    let mut float_epoch = exact.clone();
    float_epoch
        .get_document_mut("record")
        .unwrap()
        .insert("epoch", 1.0);
    let cases = [
        ("retired", exact.clone(), 1),
        (
            "last revision",
            checkpoint_document(&id, i64::MAX as u64, &checkpoint(1)).unwrap(),
            1,
        ),
        (
            "previous",
            checkpoint_document(&id, 2, &checkpoint(2)).unwrap(),
            0,
        ),
        (
            "latest",
            checkpoint_document(&id, 3, &checkpoint(3)).unwrap(),
            0,
        ),
        (
            "owner array",
            changed("sandbox_id", vec!["sbx_one", "sbx_other"].into()),
            0,
        ),
        (
            "foreign key",
            changed("_id", "sbx_other:00000000000000000001".into()),
            0,
        ),
        ("noncanonical key", changed("_id", "sbx_one:1".into()), 0),
        (
            "wrong revision",
            changed("sandbox_revision", 2_i64.into()),
            0,
        ),
        (
            "record array",
            changed(
                "record",
                vec![exact.get_document("record").unwrap().clone()].into(),
            ),
            0,
        ),
        ("missing epoch", missing_epoch, 0),
        ("epoch array", epoch_array, 0),
        ("zero epoch", zero_epoch, 0),
        ("float epoch", float_epoch, 0),
        (
            "revision array",
            changed("sandbox_revision", vec![1_i64].into()),
            0,
        ),
        (
            "schema array",
            changed("document_schema_version", vec![1_i64].into()),
            0,
        ),
    ];
    for (case, row, expected) in cases {
        rows.insert_one(row).await.unwrap();
        assert_eq!(
            rows.delete_many(filter.clone())
                .await
                .unwrap()
                .deleted_count,
            expected,
            "{case}"
        );
        rows.delete_many(doc! {}).await.unwrap();
    }
    db.drop().await.unwrap();
}

fn archive(epoch: u64, object_reference: &str, digest_digit: &str) -> SandboxCheckpointRef {
    SandboxCheckpointRef::seal(
        &CheckpointReceipt {
            epoch,
            object_reference: object_reference.into(),
            sha256: digest_digit.repeat(64),
            writers: WriterState::Held,
        },
        &[],
        "2026-09-05T00:00:00Z",
    )
    .unwrap()
}

#[test]
fn checkpoint_documents_are_explicitly_schema_v1() {
    let id = SandboxId("sbx_checkpoint".into());
    let archive = b"conversation snapshot".to_vec();
    let conversation = SandboxCheckpointConversation::new(
        AgentId("agt_checkpoint".into()),
        "conversation-checkpoint",
        ConversationSnapshot {
            conversation_id: "conversation-checkpoint".into(),
            archive_sha256: layer3_adapter::permanent_custody::digest(&archive),
            archive,
        },
    )
    .unwrap();
    let checkpoint = SandboxCheckpointRef::seal(
        &CheckpointReceipt {
            epoch: 1,
            object_reference: "objects/checkpoint".into(),
            sha256: "a".repeat(64),
            writers: WriterState::Held,
        },
        &[conversation],
        "2026-09-05T00:00:00Z",
    )
    .unwrap();
    let document = checkpoint_document(&id, 4, &checkpoint).unwrap();
    assert_eq!(document.get_i64("document_schema_version").unwrap(), 1);
    assert_eq!(document.get_str("sandbox_id").unwrap(), id.as_str());
    assert_eq!(document.get_i64("sandbox_revision").unwrap(), 4);
}

#[test]
fn checkpoint_index_supports_retention_and_purge_by_sandbox() {
    let index = checkpoint_indexes().remove(0);
    assert_eq!(index.keys, doc! { "sandbox_id": 1, "sandbox_revision": -1 });
    assert_eq!(
        index.options.unwrap().name.as_deref(),
        Some("checkpoints_sandbox_revision")
    );
}

#[test]
fn retention_selects_only_an_evicted_unshared_archive() {
    let first = archive(1, "home-first.cma", "a");
    let second = archive(2, "home-second.cma", "b");
    let third = archive(3, "home-third.cma", "c");
    let current = SandboxCheckpointHistory {
        latest: Some(second.clone()),
        previous: Some(first.clone()),
    };
    let retained = SandboxCheckpointHistory {
        latest: Some(third),
        previous: Some(second),
    };
    assert_eq!(evicted_archives(&current, &retained), vec![&first]);

    let shared = SandboxCheckpointHistory {
        latest: retained.latest,
        previous: Some(first.clone()),
    };
    assert_eq!(
        evicted_archives(&current, &shared),
        vec![current.latest.as_ref().unwrap()]
    );

    let latest_only = SandboxCheckpointHistory {
        latest: shared.latest,
        previous: None,
    };
    assert_eq!(
        evicted_archives(&current, &latest_only),
        vec![&first, current.latest.as_ref().unwrap()]
    );
}

#[test]
fn each_archive_of_the_history_is_compared() {
    use HeldArchive::{Latest, Previous};
    let (first, second, third) = (Some("first"), Some("second"), Some("third"));
    for (history, latest, previous, evicted) in [
        ((first, second), third, second, &[Previous][..]),
        ((first, second), third, first, &[Latest]),
        ((first, second), second, first, &[]),
        // Both are evicted, and the older one goes first.
        ((first, second), third, None, &[Previous, Latest]),
        ((first, second), None, None, &[Previous, Latest]),
        ((None, second), third, None, &[Latest]),
        ((first, None), third, None, &[Previous]),
        ((None, None), third, second, &[]),
    ] {
        let found = checkpoint_archives_evicted(history.0, history.1, latest, previous);
        assert_eq!(found, evicted, "{history:?}");
    }
}

#[test]
fn only_an_attempt_without_a_write_starts_again() {
    type End = CheckpointAttemptEnd<u8, &'static str, &'static str, u64, char>;
    use CheckpointAttemptNext as Next;
    let sent = |outcome, at| End::Sent {
        outcome,
        at,
        written: 'w',
    };
    for (end, next) in [
        (End::NeedMembers(3), Next::Admit(3)),
        (End::Refused("conflict"), Next::Refused("conflict")),
        (
            End::Driver {
                transient: true,
                error: "busy",
            },
            Next::Again("busy"),
        ),
        (
            End::Driver {
                transient: false,
                error: "gone",
            },
            Next::Unpublished("gone"),
        ),
        (
            sent(CommitResolution::Committed, None),
            Next::Published('w'),
        ),
        (
            sent(CommitResolution::Retry("busy"), Some(7)),
            Next::Again("busy"),
        ),
        (
            sent(CommitResolution::Failed("gone"), Some(7)),
            Next::Unavailable("gone"),
        ),
        (
            sent(CommitResolution::Unknown("lost"), Some(7)),
            Next::Read {
                error: "lost",
                at: 7,
                written: 'w',
            },
        ),
        (
            sent(CommitResolution::Unknown("lost"), None),
            Next::Unreadable("lost"),
        ),
    ] {
        assert_eq!(checkpoint_attempt_next(end), next);
    }
}

#[test]
fn only_an_explained_refusal_is_compared() {
    for (duplicate, conflict, nonblocking, compared) in [
        (true, false, false, true),
        (true, false, true, true),
        (false, true, true, true),
        (false, true, false, false),
        (false, false, true, false),
        (false, false, false, false),
    ] {
        assert_eq!(
            checkpoint_refusal_compared(duplicate, conflict, nonblocking),
            compared
        );
    }
    let refusal = SandboxStoreError::Conflict;
    let readback = SandboxStoreError::Unavailable("checkpoint read failed".into());
    assert_eq!(checkpoint_refusal_answer(refusal.clone(), Ok(true)), Ok(()));
    assert_eq!(
        checkpoint_refusal_answer(refusal.clone(), Ok(false)),
        Err(refusal.clone())
    );
    assert_eq!(
        checkpoint_refusal_answer(refusal, Err(readback.clone())),
        Err(readback)
    );
}

#[tokio::test]
async fn a_failure_before_the_commit_keeps_its_kind() {
    let members = failed_before_commit(PublishError::NeedMembers(vec!["member".into()]));
    assert!(matches!(members, CheckpointAttemptEnd::NeedMembers(names) if names == ["member"]));
    let refused = failed_before_commit(SandboxStoreError::Conflict.into());
    assert!(matches!(
        refused,
        CheckpointAttemptEnd::Refused(SandboxStoreError::Conflict)
    ));
    let transient = "TransientTransactionError";
    let unknown = "UnknownTransactionCommitResult";
    for (labels, repeated) in [
        (vec![transient], true),
        (vec![], false),
        (vec![transient, unknown], false),
    ] {
        let reply = doc! {"ok": 0, "code": 112, "errmsg": "fixture", "errorLabels": labels};
        let peer = super::mongo_peer::Peer::start([reply]).await;
        let rows = peer.client.database("peer").collection::<Document>("rows");
        let error = rows.delete_one(doc! {}).await.unwrap_err();
        assert!(matches!(
            failed_before_commit(PublishError::Driver(error)),
            CheckpointAttemptEnd::Driver { transient, .. } if transient == repeated
        ));
    }
}

#[test]
fn every_step_keeps_its_error() {
    let refused = || SandboxStoreError::Conflict;
    let driver = || Error::custom("driver");
    for error in [
        PublishError::from(FenceError::Domain(refused())),
        TransactionLogError::Domain(refused()).into(),
        LifecycleLoadError::Domain(refused()).into(),
        EventAppendError::Domain(refused()).into(),
    ] {
        assert!(matches!(
            error,
            PublishError::Domain(SandboxStoreError::Conflict)
        ));
    }
    for error in [
        PublishError::from(FenceError::Driver(driver())),
        TransactionLogError::Driver(driver()).into(),
        LifecycleLoadError::Driver(driver()).into(),
        EventAppendError::Driver(driver()).into(),
        RetentionError::Driver(driver()).into(),
    ] {
        assert!(matches!(error, PublishError::Driver(_)));
    }
    assert!(matches!(
        PublishError::from(RetentionError::Corrupt("archive")),
        PublishError::Domain(SandboxStoreError::Corrupt(detail)) if detail == "archive"
    ));
}
