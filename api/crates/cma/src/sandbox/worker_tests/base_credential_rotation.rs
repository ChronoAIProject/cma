use super::harness::fenced_mongo::Fixture;
use super::*;
use layer2_core::agent_ownership::WorkScope;
use mongodb::bson::doc;

pub(super) async fn assert_historical_receiver_reservation(
    fixture: &Fixture,
    scope: &WorkScope<'_>,
    sandbox: &Sandbox,
) {
    let store = &fixture.store;
    let incumbent = WorkScope {
        member_instance_id: "fixture-incumbent",
        protocol: scope.protocol,
        buckets: scope.buckets,
        placement_revision: scope.placement_revision,
    };
    let initial = store
        .reserve_active_credential_receiver(&incumbent, sandbox, 0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(initial.owner_epoch, 1);
    assert_eq!(initial.write_fence, 1);
    assert!(initial.expires_at_ms > initial.server_now_ms);
    let replay = store
        .reserve_active_credential_receiver(&incumbent, sandbox, 0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(replay.owner_epoch, initial.owner_epoch);
    assert_eq!(replay.expires_at_ms, initial.expires_at_ms);
    assert!(store
        .reserve_active_credential_receiver(scope, sandbox, initial.owner_epoch)
        .await
        .unwrap()
        .is_none());
    assert_receiver_requires_exact_grant(fixture, &incumbent, scope, sandbox, initial.owner_epoch)
        .await;

    let mut wrong_boot = sandbox.clone();
    let wrong_boot_id = "c".repeat(32);
    wrong_boot.runtime.as_mut().unwrap().boot_id = Some(wrong_boot_id.clone());
    let id = doc! { "_id": sandbox.id.as_str() };
    fixture
        .rows
        .update_one(
            id.clone(),
            doc! { "$set": { "record.runtime.boot_id": wrong_boot_id } },
        )
        .await
        .unwrap();
    assert!(store
        .read_active_credential_receiver(&incumbent, &wrong_boot, initial.owner_epoch)
        .await
        .unwrap()
        .is_none());
    let original = sandbox.runtime.as_ref().unwrap().boot_id.as_ref().unwrap();
    fixture
        .rows
        .update_one(
            id,
            doc! { "$set": {
                "record.runtime.boot_id": original,
                "active_credential_receiver.expires_at_ms": 0_i64,
            } },
        )
        .await
        .unwrap();
    let successor = store
        .reserve_active_credential_receiver(scope, sandbox, initial.owner_epoch)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(successor.owner_epoch, 2);
    assert!(store
        .read_active_credential_receiver(&incumbent, sandbox, initial.owner_epoch)
        .await
        .unwrap()
        .is_none());
    assert!(store
        .read_active_credential_receiver(scope, sandbox, successor.owner_epoch)
        .await
        .unwrap()
        .is_some());
}

async fn assert_receiver_requires_exact_grant(
    fixture: &Fixture,
    incumbent: &WorkScope<'_>,
    successor: &WorkScope<'_>,
    sandbox: &Sandbox,
    epoch: u64,
) {
    let id = doc! { "_id": sandbox.id.as_str() };
    let original = fixture.rows.find_one(id.clone()).await.unwrap().unwrap();
    let exact = original.get_document("active_credential_receiver").unwrap();
    let mut invalid = Vec::new();
    let mut damaged = exact.clone();
    damaged.insert(
        "member",
        [incumbent.member_instance_id, successor.member_instance_id],
    );
    invalid.push(damaged);
    let mut damaged = exact.clone();
    damaged.insert("epoch", [exact.get_i64("epoch").unwrap()]);
    invalid.push(damaged);
    let mut damaged = exact.clone();
    damaged.remove("expires_at_ms");
    invalid.push(damaged);
    let mut damaged = exact.clone();
    damaged.insert("expires_at_ms", mongodb::bson::Bson::Null);
    invalid.push(damaged);
    let mut damaged = exact.clone();
    damaged.insert("expires_at_ms", [0_i64]);
    invalid.push(damaged);

    for grant in invalid {
        fixture
            .rows
            .update_one(
                id.clone(),
                doc! { "$set": { "active_credential_receiver": grant } },
            )
            .await
            .unwrap();
        let before = fixture.rows.find_one(id.clone()).await.unwrap();
        for scope in [incumbent, successor] {
            assert!(fixture
                .store
                .read_active_credential_receiver(scope, sandbox, epoch)
                .await
                .unwrap()
                .is_none());
            assert!(fixture
                .store
                .reserve_active_credential_receiver(scope, sandbox, epoch)
                .await
                .unwrap()
                .is_none());
        }
        assert_eq!(fixture.rows.find_one(id.clone()).await.unwrap(), before);
    }
    fixture.rows.replace_one(id, original).await.unwrap();
}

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
