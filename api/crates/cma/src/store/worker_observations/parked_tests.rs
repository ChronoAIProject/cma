use super::*;

fn row(op: MajorOpKind, attempts: u32, seconds: u64) -> Document {
    let now = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    doc! { "work_pending": true, "work_ready_at": layer2_core::rfc3339_at(now + Duration::from_secs(seconds)),
    "work_lease_expires_at": bson::Bson::Null, "op_lease": { "op_kind": bson::serialize_to_bson(&op).unwrap() },
    "record": { "updated_at": layer2_core::rfc3339_at(now),
        "work": { "attempts": i64::from(attempts) } } }
}

#[test]
fn parked_projection_distinguishes_pending_probes_from_foreground_work_and_reset_attempts() {
    let maintenance = MajorOpKind::StopAgent;
    assert_eq!(
        parked_step("agents", &row(maintenance, 13, 1800)),
        Ok(Some("stop_agent"))
    );
    assert_eq!(
        parked_step("agents", &row(maintenance, 4, 1800)),
        Ok(Some("stop_agent"))
    );
    assert_eq!(parked_step("agents", &row(maintenance, 0, 1800)), Ok(None));
    assert_eq!(parked_step("agents", &row(maintenance, 12, 300)), Ok(None));
    assert_eq!(
        parked_step("agents", &row(MajorOpKind::StartAgent, 50, 1800)),
        Ok(None)
    );
    assert_eq!(
        parked_step("sandboxes", &row(MajorOpKind::PauseSandbox, 13, 1800)),
        Ok(Some("pause_sandbox"))
    );
    assert_eq!(
        parked_step("sandboxes", &row(MajorOpKind::ReviveSandbox, 13, 1800)),
        Ok(None)
    );
}

#[test]
fn malformed_projection_does_not_claim_a_complete_population() {
    assert_eq!(parked_step("agents", &doc! {}), Err(()));
    let mut invalid = row(MajorOpKind::StopAgent, 13, 1800);
    invalid
        .get_document_mut("record")
        .unwrap()
        .insert("updated_at", "bad");
    assert_eq!(parked_step("agents", &invalid), Err(()));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn parked_projection_uses_existing_indexes_and_refuses_truncated_samples() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!(
        "cma_retry_observations_{}",
        uuid::Uuid::new_v4().simple()
    ));
    for worker in ["agents", "sandboxes"] {
        let mut keys = doc! { "work_pending": 1, "work_ready_at": 1, "work_lease_expires_at": 1 };
        let mut options = mongodb::options::IndexOptions::default();
        if worker == "agents" {
            keys.insert("_id", 1);
            options.name = Some("agents_due_work".into());
        }
        database
            .collection::<Document>(worker)
            .create_index(
                mongodb::IndexModel::builder()
                    .keys(keys)
                    .options(options)
                    .build(),
            )
            .await
            .unwrap();
    }
    let agents = database.collection::<Document>("agents");
    let operation = MajorOpKind::StopAgent;
    agents.insert_one(row(operation, 13, 1800)).await.unwrap();
    agents
        .insert_one(row(MajorOpKind::StartAgent, 13, 1800))
        .await
        .unwrap();
    let observer = ParkedObserver::new(database.clone());
    assert_eq!(
        observer.read("agents").await.unwrap(),
        BTreeMap::from([("stop_agent", 1)])
    );
    assert!(observer.read("sandboxes").await.unwrap().is_empty());
    agents
        .insert_many((0..ROW_LIMIT).map(|_| row(operation, 13, 1800)))
        .await
        .unwrap();
    assert!(observer.read("agents").await.is_err());
    database.drop().await.unwrap();
}
