use cma_core_store::checkpoint_publication::{
    checkpoint_document, checkpoint_id, publication_matches, read_checkpoint,
    rules::{checkpoint_publication_confirmed, checkpoint_schema_known},
    PublicationReceipt,
};
use layer2_core::{
    sandbox::{store::SandboxStoreError, SandboxCheckpointRef},
    SandboxId,
};
use layer3_adapter::{CheckpointReceipt, WriterState};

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
        let row = checkpoint_document(&receipt.sandbox.id, 1, &checkpoint(epoch)).unwrap();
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
}
