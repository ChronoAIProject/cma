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

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn allocated_completeness_covers_pause_and_resume_inside_minutes() {
    use layer2_core::sandbox_usage::timestamp;

    const PAUSE: &str = "2026-09-05T00:01:25Z";
    const RESUME: &str = "2026-09-05T00:03:25Z";
    const THROUGH: &str = "2026-09-05T00:04:00Z";

    let mut fixture = allocated_fixture().await;
    let mut enabled = config();
    enabled.completeness_enabled = true;
    fixture.store = fixture
        .store
        .clone()
        .with_usage_capture(Some(enabled))
        .await
        .unwrap();
    let mut parent = provisioning_parent(&fixture).await;
    let mut source = record_source(&fixture, &parent, None, 1, NOW).await;
    parent.runtime = Some(RuntimeBinding {
        runtime_id: "mid-minute-start".into(),
        runtime_version: "image-fixture".into(),
        bound_at: NOW.into(),
        boot_id: None,
        provision_generation: Some(1),
    });
    parent.lifecycle.runtime_generation_high_water = 1;
    parent.lifecycle.home = Some(retained_home(&parent.id));
    parent
        .transition(SandboxStatus::Active, NOW.into(), None)
        .unwrap();
    source = record_source(&fixture, &parent, Some(&source), 2, NOW).await;
    parent
        .transition(SandboxStatus::Pausing, PAUSE.into(), None)
        .unwrap();
    source = record_source(&fixture, &parent, Some(&source), 3, PAUSE).await;
    let previous_runtime = parent.runtime.take().unwrap();
    parent
        .transition(SandboxStatus::Paused, PAUSE.into(), None)
        .unwrap();
    source = record_source(&fixture, &parent, Some(&source), 4, PAUSE).await;
    parent
        .transition(SandboxStatus::Reviving, RESUME.into(), None)
        .unwrap();
    source = record_source(&fixture, &parent, Some(&source), 5, RESUME).await;
    parent.runtime = Some(RuntimeBinding {
        runtime_id: "mid-minute-resume".into(),
        bound_at: RESUME.into(),
        provision_generation: Some(2),
        ..previous_runtime
    });
    parent.lifecycle.runtime_generation_high_water = 2;
    parent
        .transition(SandboxStatus::Active, RESUME.into(), None)
        .unwrap();
    source = record_source(&fixture, &parent, Some(&source), 6, RESUME).await;
    let projected = record_source(&fixture, &parent, Some(&source), 6, THROUGH).await;
    assert_eq!(projected.totals.uptime_seconds, 120);
    assert_eq!(projected.totals.disk_gib_seconds, 240);

    let frozen = events(&fixture, parent.id.as_str()).await;
    let wire = allocated_events(&fixture, &parent).await;
    assert_eq!(
        wire.iter().map(source_revisions).collect::<Vec<_>>(),
        [vec![1], vec![2, 3], vec![4, 5], vec![6, 7]]
    );
    let start = timestamp(NOW).unwrap();
    let mut slices = Vec::new();
    for fact in wire[1..]
        .iter()
        .flat_map(|event| event["facts"].as_array().unwrap())
    {
        let number = |value: &Value| value.as_str().unwrap().parse::<u64>().unwrap();
        let from = number(&fact["start_ms"]) / 1000 - start;
        let to = number(&fact["end_ms"]) / 1000 - start;
        let state = fact["lifecycle_state"].as_str().unwrap();
        let duration = to - from;
        assert_eq!(
            number(&fact["audit_time"]["retained_home_ms"]),
            duration * 1000
        );
        if state == "paused" {
            assert_eq!(number(&fact["audit_time"]["paused_ms"]), duration * 1000);
            assert_eq!(number(&fact["audit_time"]["compute_uptime_ms"]), 0);
            assert_eq!(number(&fact["quantities"]["sandbox_cpu_millis_seconds"]), 0);
            assert_eq!(number(&fact["quantities"]["sandbox_memory_mib_seconds"]), 0);
        } else {
            assert_eq!(
                number(&fact["audit_time"]["compute_uptime_ms"]),
                duration * 1000
            );
        }
        assert_eq!(
            number(&fact["quantities"]["sandbox_disk_gib_seconds"]),
            duration
        );
        slices.push((from, to, state));
    }
    slices.sort_unstable();
    assert_eq!(
        slices,
        [
            (0, 60, "active"),
            (60, 85, "active"),
            (85, 120, "paused"),
            (120, 180, "paused"),
            (180, 205, "paused"),
            (205, 240, "active"),
        ]
    );

    let statements = allocated_statements(&fixture.capture(), &frozen[0].stream_id).await;
    assert_eq!(statements.len(), 4);
    for ((statement, _), (minute, slices)) in
        statements.iter().zip([1, 2, 1, 2].into_iter().enumerate())
    {
        assert_eq!(
            statement.minute_start_ms.0,
            (start + minute as u64 * 60) * 1000
        );
        assert_eq!(statement.timeline.len(), slices);
        assert_eq!(statement.facts.len(), slices);
        assert_eq!(statement.capture_revision, statement.projected_revision);
        assert!(statement.validate().is_ok());
    }
    fixture.db.drop().await.unwrap();
    write_allocated_fixture("pause-resume-mid-minute", &frozen, &statements);
}
