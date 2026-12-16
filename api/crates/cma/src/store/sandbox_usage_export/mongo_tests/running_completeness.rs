use super::*;

async fn running() -> (Fixture, Sandbox, String) {
    let mut fixture = allocated_fixture().await;
    let mut enabled = config();
    enabled.completeness_enabled = true;
    fixture.store = fixture
        .store
        .clone()
        .with_usage_capture(Some(enabled))
        .await
        .unwrap();
    let mut parent = sandbox(layer2_core::SandboxId::generate().as_str());
    parent.owner = layer2_core::SubjectId::new(FIXTURE_OWNER);
    parent.profile.content.memory_mib = 500;
    parent.created_at = NOW.into();
    parent.updated_at = NOW.into();
    parent.last_activity_at = NOW.into();
    parent.runtime = Some(RuntimeBinding {
        runtime_id: "runtime-fixture".into(),
        runtime_version: "image-fixture".into(),
        bound_at: NOW.into(),
        boot_id: None,
        provision_generation: Some(1),
    });
    parent.lifecycle.runtime_generation_high_water = 1;
    parent.lifecycle.home = Some(continuity::retained_home(&parent.id));
    fixture.store.create_sandbox(parent.clone()).await.unwrap();
    fixture
        .store
        .append_sandbox_event(&parent.id, NOW.into(), SandboxEventKind::Created)
        .await
        .unwrap();
    let capture = fixture.capture();
    assert!(capture
        .project_one(&source_id(&parent, 1), now())
        .await
        .unwrap());
    let stream = capture
        .completeness_source_page("")
        .await
        .unwrap()
        .remove(0);
    (fixture, parent, stream)
}

fn at(seconds: u64) -> String {
    layer2_core::rfc3339_at(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds))
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn completeness_position_covers_both_events_in_a_minute() {
    for position in [5, 7] {
        let (fixture, parent, stream) = running().await;
        let capture = fixture.capture();
        let opened = layer2_core::sandbox_usage::timestamp(NOW).unwrap();
        for (revision, seconds) in (2..=7).zip([30, 60, 85, 120, 150, 180]) {
            fixture
                .store
                .checkpoint_usage_one(parent.id.as_str(), &at(opened + seconds))
                .await
                .unwrap();
            if revision <= position {
                assert!(capture
                    .project_one(&source_id(&parent, revision), now())
                    .await
                    .unwrap());
            }
            if revision == 4 {
                assert!(capture.backfill_completeness(&stream).await.unwrap());
                assert!(!capture.backfill_completeness(&stream).await.unwrap());
                assert_eq!(
                    capture.completeness_delivery_page("").await.unwrap().len(),
                    1
                );
            }
        }
        let statements = continuity::allocated_statements(&capture, &stream).await;
        let (statement, _) = statements
            .iter()
            .find(|(statement, _)| statement.minute_start_ms.0 == (opened + 60) * 1000)
            .unwrap();
        let frozen = events(&fixture, parent.id.as_str()).await;
        let mut referenced: Vec<_> = statement
            .facts
            .iter()
            .map(|fact| {
                frozen
                    .iter()
                    .find(|event| event.event_id == fact.event_id)
                    .unwrap()
                    .sequence
            })
            .collect();
        referenced.sort_unstable();
        assert_eq!(referenced, [4, 5]);
        assert_eq!(statement.positions[0].sequence.0, position);
        assert_eq!(
            statement.positions[0].digest,
            frozen[usize::try_from(position - 1).unwrap()].digest
        );
        assert!(statement.validate().is_ok());
        fixture.db.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn running_minutes_are_stated_with_the_next_capture_pending() {
    let (fixture, mut parent, stream) = running().await;
    let capture = fixture.capture();
    let opened = layer2_core::sandbox_usage::timestamp(NOW).unwrap();
    let checkpoint = |minute| at(opened + minute * 60);
    fixture
        .store
        .checkpoint_usage_one(parent.id.as_str(), &checkpoint(1))
        .await
        .unwrap();
    let mut seen = std::collections::HashSet::new();
    let mut statements = Vec::new();
    for minute in 1..=10 {
        let revision = minute + 1;
        fixture
            .store
            .checkpoint_usage_one(parent.id.as_str(), &checkpoint(minute + 1))
            .await
            .unwrap();
        assert!(!capture.backfill_completeness(&stream).await.unwrap());
        assert!(capture
            .project_one(&source_id(&parent, revision), now())
            .await
            .unwrap());
        assert!(capture.backfill_completeness(&stream).await.unwrap());
        assert!(!capture.backfill_completeness(&stream).await.unwrap());
        let ids = capture.completeness_delivery_page("").await.unwrap();
        let fresh: Vec<_> = ids
            .into_iter()
            .filter(|id| seen.insert(id.clone()))
            .collect();
        assert_eq!(fresh.len(), 1);
        let attempt = capture
            .claim_completeness(&fresh[0], &"a".repeat(64))
            .await
            .unwrap()
            .unwrap();
        let statement =
            Statement::from_value(serde_json::from_slice(&attempt.payload).unwrap()).unwrap();
        let end = opened + minute * 60;
        assert_eq!(statement.scope.start_ms.0, (end - 60) * 1000);
        assert_eq!(statement.scope.end_ms.0, end * 1000);
        assert_eq!(statement.capture_revision.0, revision);
        assert_eq!(statement.projected_revision.0, revision);
        assert_eq!(statement.capture_through_ms.0, end * 1000);
        assert_eq!(statement.timeline.len(), 1);
        assert_eq!(statement.timeline[0].source_revision.0, revision);
        let frozen = events(&fixture, parent.id.as_str()).await;
        let billed = frozen.last().unwrap();
        assert_eq!(statement.positions[0].sequence.0, billed.sequence);
        assert_eq!(statement.positions[0].digest, billed.digest);
        assert_eq!(statement.facts[0].event_id, billed.event_id);
        let payload: Value = serde_json::from_slice(&billed.payload).unwrap();
        let fact = &payload["facts"][0];
        assert_eq!(fact["quantities"]["sandbox_cpu_millis_seconds"], "60000");
        assert_eq!(fact["quantities"]["sandbox_memory_mib_seconds"], "30000");
        assert_eq!(fact["quantities"]["sandbox_disk_gib_seconds"], "60");
        statements.push((statement, attempt.payload));
    }
    let frozen = events(&fixture, parent.id.as_str()).await;
    assert_eq!(frozen.len(), 11);
    assert_eq!(statements.len(), 10);
    continuity::write_allocated_fixture("still-running", &frozen, &statements);

    assert!(capture
        .project_one(&source_id(&parent, 12), now())
        .await
        .unwrap());
    assert!(capture.backfill_completeness(&stream).await.unwrap());
    let previous = fixture.store.usage(&parent.id).await.unwrap().unwrap();
    parent.revision += 1;
    parent.runtime = None;
    parent.lifecycle.home.as_mut().unwrap().released = true;
    parent.status = SandboxStatus::Retired;
    let retired_at = opened + 11 * 60 + 25;
    let terminal = retain_source(
        &fixture,
        &parent,
        Some(&previous),
        previous.source_seq + 1,
        &at(retired_at),
    )
    .await;
    assert!(!capture.backfill_completeness(&stream).await.unwrap());
    assert!(capture
        .project_one(&source_id(&parent, terminal.revision), now())
        .await
        .unwrap());
    assert!(capture.backfill_completeness(&stream).await.unwrap());
    let partial = capture.completeness_delivery_page("").await.unwrap();
    assert_eq!(partial.len(), 12);
    let mut found = false;
    for id in partial.into_iter().filter(|id| !seen.contains(id)) {
        let attempt = capture
            .claim_completeness(&id, &"a".repeat(64))
            .await
            .unwrap()
            .unwrap();
        let statement =
            Statement::from_value(serde_json::from_slice(&attempt.payload).unwrap()).unwrap();
        if statement.scope.end_ms.0 == retired_at * 1000 {
            assert_eq!(
                statement.end_boundary,
                crate::sandbox_usage_export::completeness_contract::Boundary::Retirement
            );
            assert_eq!(statement.scope.start_ms.0, (retired_at - 25) * 1000);
            found = true;
        }
    }
    assert!(found);
    assert_statement_revision(&fixture, &stream, opened, &statements[0]).await;
    fixture.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn running_completeness_stops_at_a_real_gap() {
    let (fixture, mut parent, stream) = running().await;
    let capture = fixture.capture();
    parent.revision += 1;
    parent.name = "fixture-unmetered-revision".into();
    fixture
        .store
        .sandboxes
        .update_one(
            doc! {"_id": parent.id.as_str()},
            doc! {"$set": crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap()},
        )
        .await
        .unwrap();
    fixture
        .store
        .checkpoint_usage_one(parent.id.as_str(), MINUTE)
        .await
        .unwrap();
    assert!(!capture
        .project_one(&source_id(&parent, 2), now())
        .await
        .unwrap());
    let held = fixture
        .db
        .collection::<Document>(CAPTURES)
        .find_one(doc! {"_id": source_id(&parent, 2)})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(held.get_str("projection_hold").unwrap(), "source_gap");
    assert!(!capture.backfill_completeness(&stream).await.unwrap());
    assert!(capture
        .completeness_delivery_page("")
        .await
        .unwrap()
        .is_empty());
    fixture.db.drop().await.unwrap();
}

async fn assert_statement_revision(
    fixture: &Fixture,
    stream: &str,
    minute: u64,
    original: &(Statement, Vec<u8>),
) {
    let capture = fixture.capture();
    let before = capture.completeness_delivery_page("").await.unwrap();
    let mut session = fixture.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let mut corrected = original.0.clone();
    corrected.facts[0].evidence_revision.0 += 1;
    for statement in [original.0.clone(), corrected.clone(), corrected] {
        match capture
            .stage_statement(&mut session, stream, minute, statement)
            .await
        {
            Ok(crate::store::sandbox_usage_export::completeness::MinuteOutcome::Staged) => {}
            Ok(outcome) => panic!("unexpected completeness statement outcome: {outcome:?}"),
            Err(crate::store::sandbox_events::TransactionEventError::Domain(error)) => {
                panic!("stage completeness statement: {error}");
            }
            Err(crate::store::sandbox_events::TransactionEventError::Driver(error)) => {
                panic!("stage completeness statement: {error}");
            }
        }
    }
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
    let ids = capture.completeness_delivery_page("").await.unwrap();
    assert_eq!(ids.len(), 13);
    let mut found = false;
    for id in ids.into_iter().filter(|id| !before.contains(id)) {
        if let Some(attempt) = capture
            .claim_completeness(&id, &"a".repeat(64))
            .await
            .unwrap()
        {
            let statement =
                Statement::from_value(serde_json::from_slice(&attempt.payload).unwrap()).unwrap();
            assert_eq!(statement.revision.0, 2);
            assert_eq!(
                statement.previous_statement_digest.as_deref(),
                Some(records::hash(&original.1).as_str())
            );
            found = true;
        }
    }
    assert!(found);
}
