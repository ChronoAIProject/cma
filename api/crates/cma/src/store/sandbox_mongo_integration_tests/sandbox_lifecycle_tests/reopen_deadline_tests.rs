use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn issue_1164_mongo_reopen_deadline_reads_first_failure_after_phase_progress() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let name = format!("reopen_deadline_{}", uuid::Uuid::new_v4().simple());
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let sandbox = SandboxId("sbx_reopen_deadline_fixture".into());
    let failure = || {
        SandboxEventKind::Historical(serde_json::json!({
            "type": "work_step_failed",
            "step": {"kind": "run_lifecycle_operation"},
            "failure": {"class": "retryable_transient", "detail": "synthetic retry"},
        }))
    };
    let events = [
        ("00", failure()),
        (
            "01",
            SandboxEventKind::Historical(serde_json::json!({
                "type": "work_step_completed",
                "step": {"kind": "run_lifecycle_operation"},
            })),
        ),
        ("02", failure()),
        ("03", failure()),
    ];
    let documents = events
        .into_iter()
        .enumerate()
        .map(|(index, (second, kind))| {
            event_document(&SandboxEvent {
                sandbox_id: sandbox.clone(),
                seq: index as u64 + 1,
                appended_at: format!("2026-01-01T00:00:{second}Z"),
                kind,
            })
            .unwrap()
        })
        .collect::<Vec<_>>();
    store.sandbox_events.insert_many(documents).await.unwrap();
    assert_eq!(
        store
            .lifecycle_retry_started_at(&sandbox, "2026-01-01T00:00:00Z")
            .await
            .unwrap()
            .as_deref(),
        Some("2026-01-01T00:00:02Z"),
    );
    client.database(&name).drop().await.unwrap();
}
