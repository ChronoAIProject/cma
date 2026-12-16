use super::*;
use layer2_core::sandbox::SandboxHome;
use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};

pub(super) fn retained_home(id: &layer2_core::SandboxId) -> Box<SandboxHome> {
    let mut home = SandboxHome::reserve(
        id,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture-home".into(),
            capacity_gib: 1,
            template_name: "fixture-seed".into(),
            template_generation: "fixture-generation".into(),
        },
    )
    .unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "fixture-volume".into(),
        storage_generation: "fixture-home-generation".into(),
    })
    .unwrap();
    Box::new(home)
}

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
    // The correction predecessor uses the original references and source digest.
    let correction = serde_json::json!({
        "source_refs": predecessor["source_refs"],
        "source_digest": predecessor["source_digest"],
    });
    assert_eq!(correction["source_refs"], original_wire["source_refs"]);
    assert_eq!(source_revisions(&predecessor), [2, 3]);
    assert_eq!(correction["source_digest"], original_wire["source_digest"]);
    restarted.db.drop().await.unwrap();
}

pub(super) async fn allocated_statements(
    capture: &CaptureStore,
    stream_id: &str,
) -> Vec<(Statement, Vec<u8>)> {
    while capture.backfill_completeness(stream_id).await.unwrap() {}
    let mut statements = Vec::new();
    for id in capture.completeness_delivery_page("").await.unwrap() {
        let attempt = capture
            .claim_completeness(&id, &"a".repeat(64))
            .await
            .unwrap()
            .unwrap();
        let statement =
            Statement::from_value(serde_json::from_slice(&attempt.payload).unwrap()).unwrap();
        statements.push((statement, attempt.payload));
    }
    statements.sort_by_key(|(statement, _)| statement.minute_start_ms.0);
    statements
}

pub(super) fn write_allocated_fixture(
    case: &str,
    frozen: &[FrozenUsageEvent],
    statements: &[(Statement, Vec<u8>)],
) {
    let Some(directory) = std::env::var_os("CMA_USAGE_CONTINUITY_FIXTURE_DIR") else {
        return;
    };
    let directory = std::path::PathBuf::from(directory).join(case);
    std::fs::create_dir_all(&directory).unwrap();
    let requests = frozen
        .iter()
        .enumerate()
        .map(|(index, event)| {
            let kind = if index == 0 { "opening" } else { "usage" };
            (kind, event.payload.as_slice())
        })
        .chain(
            statements
                .iter()
                .map(|(_, bytes)| ("completeness", bytes.as_slice())),
        );
    let requests: Vec<_> = requests
        .enumerate()
        .map(|(index, (kind, bytes))| (format!("{:02}-{kind}.json", index + 1), bytes))
        .collect();
    let count = frozen.len();
    let expected = serde_json::json!({
        "highest": count, "custody": count, "validated": count,
        "requests": requests.iter().map(|(file, _)| serde_json::json!({
            "file": file, "validation_status": "validated", "validation_reason": null
        })).collect::<Vec<_>>(),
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
