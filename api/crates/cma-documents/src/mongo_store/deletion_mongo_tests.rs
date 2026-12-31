use super::*;

#[test]
fn deletion_obligation_encodes_the_exact_tombstone_and_ready_activation() {
    use crate::document_artifacts::{DocumentDeletionReceipt, DocumentTombstone};
    use crate::mongo_store::deletion::obligation;

    let prior = DocumentTombstone {
        owner_hash: "owner-hash".into(),
        request_hash: "request-hash".into(),
        expected_revision: 7,
        receipt: DocumentDeletionReceipt {
            id: "doc_example".into(),
            revision: 8,
            deleted_at: "2026-01-01T00:00:00Z".into(),
        },
    };
    let activation_id = "12345678-1234-1234-abcd-123456789abc";
    let inventory = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let activation = doc! {
        "document_schema_version": 1_i64,
        "kind": "activation",
        "phase": "ready",
        "activation_id": activation_id,
        "inventory_sha256": inventory,
        "baseline_rows": 2_i64,
        "next_row": 2_i64,
    };
    assert_eq!(
        obligation(&prior, &activation),
        Ok(doc! {
            "_id": "deletion:owner-hash:doc_example",
            "document_schema_version": 1_i64,
            "kind": "deletion",
            "owner_hash": "owner-hash",
            "document_id": "doc_example",
            "request_hash": "request-hash",
            "revision": 8_i64,
            "deleted_at": "2026-01-01T00:00:00Z",
            "activation_id": activation_id,
            "inventory_sha256": inventory,
        }),
    );
    let mut malformed = activation;
    malformed.insert("inventory_sha256", 1_i64);
    assert_eq!(
        obligation(&prior, &malformed),
        Err(DocumentError::Unavailable)
    );
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set with test failpoints"]
async fn document_deletion_retains_ordered_revision_and_mutation_audit() {
    let database = database().await;
    let admin = database.client().database("admin");
    let store =
        MongoDocumentStore::new(database.clone(), Arc::new(TestHooks)).with_source_commits(true);
    store.ensure_indexes().await.unwrap();
    let quota = store.quota(true);
    let inventory = activate(&quota, &database, &[]).await;
    let service = service(&store, Arc::new(Blobs::default()), true)
        .with_directory(memory::recipient_directory(&["guest"]))
        .with_deletion_enabled(true);
    let owner = owner();
    let guest = Caller::new(
        SubjectId::new("guest"),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let created = service.create(&owner, "create", create()).await.unwrap();
    let id = &created.id;
    let initial = store.get(id).await.unwrap().unwrap();
    service
        .update(&owner, id, "second", edit(1, "Second", Some("replacement")))
        .await
        .unwrap();
    let second = store.get(id).await.unwrap().unwrap();
    let second_key = second.receipts.keys().next().unwrap().clone();
    service
        .update(&owner, id, "third", edit(2, "Third", Some("original")))
        .await
        .unwrap();
    let third = store.get(id).await.unwrap().unwrap();
    let third_key = third
        .receipts
        .keys()
        .find(|key| key.as_str() != second_key.as_str())
        .unwrap()
        .clone();
    let shared = service
        .grant(
            &owner,
            id,
            "share",
            "guest",
            GrantDocument {
                expected_revision: 3,
                permission: DocumentPermission::Read,
            },
        )
        .await
        .unwrap();
    assert!(service.read(&guest, id, None).await.is_ok());
    let live = store.get(id).await.unwrap().unwrap();
    assert_eq!(
        live.revisions
            .iter()
            .map(|r| r.metadata.revision)
            .collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert_eq!(
        live.revisions[0].metadata.sha256,
        live.revisions[2].metadata.sha256
    );
    assert_ne!(
        live.revisions[0].metadata.sha256,
        live.revisions[1].metadata.sha256
    );
    let charged = usage(&quota, "owner").await;
    admin.run_command(doc! {"configureFailPoint": "failCommand", "mode": "alwaysOn", "data": {"failCommands": ["commitTransaction"], "writeConcernError": {"code": 64, "errmsg": "fixture lost acknowledgement"}}}).await.unwrap();
    let uncertain = service.delete(&owner, id, "delete", shared.revision).await;
    settle_injected_commit(&admin, &database).await;
    let row = store
        .rows
        .find_one(doc! {"_id": id})
        .await
        .unwrap()
        .unwrap();
    let (tombstone, audit) = crate::mongo_store::deletion::decode_audit(&row)
        .unwrap()
        .unwrap();
    let mut changed = row.clone();
    changed.insert("extra", true);
    assert!(matches!(
        crate::mongo_store::deletion::decode_audit(&changed),
        Err(DocumentError::Corrupt)
    ));
    let receipt = service
        .delete(&owner, id, "delete", shared.revision)
        .await
        .unwrap();
    match uncertain {
        Ok(first) => assert_eq!(first, receipt),
        Err(error) => assert_eq!(error, DocumentError::Unavailable),
    }
    assert_eq!(tombstone.receipt, receipt);
    let marker_id = format!("deletion:{}:{}", tombstone.owner_hash, id);
    let marker = quota
        .rows
        .find_one(doc! {"_id": &marker_id})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        marker,
        doc! {
            "_id": &marker_id,
            "document_schema_version": 1_i64,
            "kind": "deletion",
            "owner_hash": &tombstone.owner_hash,
            "document_id": id,
            "request_hash": &tombstone.request_hash,
            "revision": receipt.revision as i64,
            "deleted_at": &receipt.deleted_at,
            "activation_id": &inventory.activation,
            "inventory_sha256": &inventory.digest,
        }
    );
    assert_eq!(
        mongodb::bson::serialize_to_bson(&audit).unwrap(),
        mongodb::bson::serialize_to_bson(&live).unwrap()
    );
    for (record, body, edit) in [
        (&initial, "original", None),
        (&second, "replacement", Some((1, second_key.as_str()))),
        (&third, "original", Some((2, third_key.as_str()))),
    ] {
        assert!(
            !reconcile_after_majority_read(&store, record, &reservation(id, body), edit)
                .await
                .unwrap()
        );
    }
    for caller in [&owner, &guest] {
        assert_eq!(
            service.read(caller, id, None).await,
            Err(DocumentError::NotFound)
        );
        assert_eq!(
            service.source(caller, id, None, Some(1)).await,
            Err(DocumentError::NotFound)
        );
        assert!(matches!(
            service.revisions(caller, id, None, 0, 25).await,
            Err(DocumentError::NotFound)
        ));
        assert!(service
            .list(caller, &DocumentQuery::default())
            .await
            .unwrap()
            .items
            .is_empty());
    }
    assert_eq!(usage(&quota, "owner").await, charged);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn document_deletion_missing_live_revision_aborts_owner_fence() {
    let database = database().await;
    let store =
        MongoDocumentStore::new(database.clone(), Arc::new(TestHooks)).with_source_commits(true);
    store.ensure_indexes().await.unwrap();
    let quota = store.quota(true);
    activate(&quota, &database, &[]).await;
    let service = service(&store, Arc::new(Blobs::default()), true);
    let created = service.create(&owner(), "create", create()).await.unwrap();
    let hash = digest(b"owner");
    let owner_key = format!("owner:{hash}");
    let before = quota.rows.find_one(doc! {"_id": &owner_key}).await.unwrap().unwrap();
    let prior = DocumentTombstone {
        owner_hash: hash,
        request_hash: digest(b"delete"),
        expected_revision: 2,
        receipt: DocumentDeletionReceipt {
            id: created.id.clone(),
            revision: 3,
            deleted_at: created.updated_at,
        },
    };
    assert!(!store.delete("owner", &prior).await.unwrap());
    assert_eq!(store.get(&created.id).await.unwrap().unwrap().metadata.revision, 1);
    assert_eq!(quota.rows.find_one(doc! {"_id": &owner_key}).await.unwrap(), Some(before));
    assert_eq!(quota.rows.count_documents(doc! {"kind": "deletion"}).await.unwrap(), 0);
    database.drop().await.unwrap();
}
