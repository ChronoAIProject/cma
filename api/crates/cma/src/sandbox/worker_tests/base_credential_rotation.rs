use super::harness::fenced_mongo::Fixture;
use super::*;
use layer2_core::agent_ownership::WorkScope;
use mongodb::bson::doc;

pub(super) async fn assert_rotation_due_uses_age_or_expiry(
    fixture: &Fixture,
    scope: &WorkScope<'_>,
    sandbox: &Sandbox,
) {
    let now = SystemTime::now();
    let slack = Duration::from_secs(30);
    let due_times = [
        (
            now - CREDENTIAL_ROTATION_AGE + slack,
            now + Duration::from_secs(86_400),
            false,
        ),
        (
            now - CREDENTIAL_ROTATION_AGE - slack,
            now + Duration::from_secs(86_400),
            true,
        ),
        (now, now + CREDENTIAL_EXPIRY_MARGIN + slack, false),
        (now, now + CREDENTIAL_EXPIRY_MARGIN - slack, true),
    ];
    for (issued, expires, expected) in due_times {
        let updated = fixture
            .rows
            .update_one(
                doc! { "_id": sandbox.id.as_str() },
                doc! { "$set": {
                    "record.credential.current.issued_at": rfc3339_at(issued),
                    "record.credential.current.expires_at": rfc3339_at(expires),
                } },
            )
            .await
            .unwrap();
        assert_eq!(updated.matched_count, 1);
        let due = fixture
            .store
            .due_credential_deliveries(scope, None, 50)
            .await
            .unwrap();
        assert_eq!(
            due.iter().any(|(candidate, _)| candidate.id == sandbox.id),
            expected
        );
    }
    let restored = fixture.rows.update_one(
        doc! { "_id": sandbox.id.as_str() },
        doc! { "$set": { "record.credential.current": mongodb::bson::serialize_to_document(sandbox.credential.current.as_ref().unwrap()).unwrap() } },
    ).await.unwrap();
    assert_eq!(restored.matched_count, 1);
}

#[tokio::test]
async fn initial_delivery_refuses_a_managed_key_inside_the_expiry_margin() {
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    harness.credentials.expire_after(CREDENTIAL_EXPIRY_MARGIN);
    let created = harness.create().await;
    let now = start_time(&created);
    harness.run(&created.id, now).await;
    let runtime = harness.stored(&created.id).await.runtime.unwrap();
    harness.run(&created.id, now).await;
    harness.run(&created.id, now).await;
    let failed = harness.stored(&created.id).await;
    assert_eq!(failed.status, SandboxStatus::Failed);
    assert_eq!(failed.failure.as_ref().unwrap().class, "terminal_security");
    let snapshot = harness
        .backend
        .snapshot(&RuntimeHandle(runtime.runtime_id))
        .await
        .unwrap();
    assert!(!snapshot.credential_delivered);
}
