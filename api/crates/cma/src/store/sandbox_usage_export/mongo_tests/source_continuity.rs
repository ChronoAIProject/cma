use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn allocated_source_continuity_refuses_an_unretained_revision() {
    let fixture = allocated_fixture().await;
    let mut parent = provisioning_parent(&fixture).await;
    let opened = record_source(&fixture, &parent, None, 1, NOW).await;
    parent.revision += 1;
    let omitted = record_source(&fixture, &parent, Some(&opened), 1, NOW).await;
    assert_eq!(omitted.revision, 2);
    let retained = retain_source(&fixture, &parent, Some(&omitted), 1, MINUTE).await;
    let removed = fixture
        .db
        .collection::<Document>(CAPTURES)
        .delete_one(doc! {"_id":source_id(&parent, 2)})
        .await
        .unwrap();
    assert_eq!(removed.deleted_count, 1);
    assert!(fixture
        .capture()
        .project_one(&source_id(&parent, retained.revision), now())
        .await
        .is_err());
    assert_eq!(fixture.count(OUTBOX).await, 1);
    fixture.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn allocated_source_continuity_retains_the_correction_predecessor() {
    let fixture = allocated_fixture().await;
    let mut parent = provisioning_parent(&fixture).await;
    let opened = record_source(&fixture, &parent, None, 1, NOW).await;
    parent.revision += 1;
    let empty = record_source(&fixture, &parent, Some(&opened), 1, NOW).await;
    let first = record_source(&fixture, &parent, Some(&empty), 1, MINUTE).await;
    let original = events(&fixture, parent.id.as_str()).await.remove(1);
    let original_wire: Value = serde_json::from_slice(&original.payload).unwrap();
    record_source(&fixture, &parent, Some(&first), 1, TWO_MINUTES).await;
    let mut restarted = fixture;
    restarted.client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    restarted.db = restarted.client.database(restarted.db.name());
    let retained = events(&restarted, parent.id.as_str()).await.remove(1);
    assert_eq!(retained.payload, original.payload);
    assert_eq!(retained.digest, original.digest);
    let predecessor: Value = serde_json::from_slice(&retained.payload).unwrap();
    // Allocated usage currently has no correction writer. Use its immutable
    // predecessor as the input to the correction source-proof contract.
    let correction = serde_json::json!({
        "source_refs": predecessor["source_refs"],
        "source_digest": predecessor["source_digest"],
    });
    assert_eq!(correction["source_refs"], original_wire["source_refs"]);
    assert_eq!(source_revisions(&predecessor), [2, 3]);
    assert_eq!(correction["source_digest"], original_wire["source_digest"]);
    restarted.db.drop().await.unwrap();
}

pub(super) fn write_allocated_fixture(
    frozen: &[FrozenUsageEvent],
    statements: &[(Statement, Vec<u8>)],
) {
    let Some(directory) = std::env::var_os("CMA_USAGE_CONTINUITY_FIXTURE_DIR") else {
        return;
    };
    let directory = std::path::PathBuf::from(directory).join("pause-resume");
    std::fs::create_dir_all(&directory).unwrap();
    let requests: [(&str, &[u8]); 5] = [
        ("01-opening.json", &frozen[0].payload),
        ("02-usage.json", &frozen[1].payload),
        ("03-usage.json", &frozen[2].payload),
        ("04-completeness.json", &statements[0].1),
        ("05-completeness.json", &statements[1].1),
    ];
    let expected = serde_json::json!({
        "highest": 3, "custody": 3, "validated": 3,
        "requests": requests.each_ref().map(|(file, _)| serde_json::json!({
            "file": file, "validation_status": "validated", "validation_reason": null
        })),
    });
    for (name, payload) in requests {
        std::fs::write(directory.join(name), payload).unwrap();
    }
    std::fs::write(
        directory.join("expected.json"),
        serde_json::to_vec_pretty(&expected).unwrap(),
    )
    .unwrap();
}
