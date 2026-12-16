use super::*;
use layer2_core::platform_service::{SandboxQuotaOverride, SandboxQuotaStore};
use layer2_core::StoreError;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn sandbox_quotas_share_the_admission_fence_across_replicas() {
    let (client, name) = database("quota_override").await;
    let primary = routed_store(&client, &name)
        .await
        .with_public_owner_sandbox_limit(NonZeroU16::new(2));
    let peer = routed_store(&client, &name)
        .await
        .with_public_owner_sandbox_limit(NonZeroU16::new(2));
    let owner = SubjectId::new("public");
    register(&client, &name, owner.as_str()).await;
    let (left, right) = tokio::join!(
        primary.change_quota(&owner, 0, Some(20)),
        peer.change_quota(&owner, 0, Some(20)),
    );
    assert!(matches!(
        (left, right),
        (Ok(_), Err(StoreError::RevisionConflict { .. }))
            | (Err(StoreError::RevisionConflict { .. }), Ok(_))
    ));
    let (quota, public) = peer.read_quota(&owner).await.unwrap();
    assert_eq!(
        quota,
        SandboxQuotaOverride {
            revision: 1,
            limit: Some(20)
        }
    );
    assert_eq!(public, Some(2));
    let admissions = futures_util::future::join_all((0..6).map(|index| {
        let store = if index % 2 == 0 { &primary } else { &peer };
        let mut request = create("public", index, SandboxOrigin::Manual);
        request.live_limit = 1;
        store.admit_sandbox(request)
    }))
    .await;
    let mut accepted = 0;
    for result in admissions {
        match result {
            Ok(SandboxAdmissionResult::Created(_)) => accepted += 1,
            Err(SandboxStoreError::LimitReached {
                limit: 2, live: 2, ..
            }) => {}
            result => panic!("unexpected admission {result:?}"),
        }
    }
    assert_eq!(accepted, 2);
    primary.change_quota(&owner, 1, Some(0)).await.unwrap();
    assert!(matches!(
        peer.admit_sandbox(create("public", 8, SandboxOrigin::Manual))
            .await,
        Err(SandboxStoreError::LimitReached {
            limit: 0,
            live: 2,
            ..
        })
    ));
    let snapshot = peer.owner_capacity(&owner).await.unwrap();
    assert_eq!(snapshot.quota.limit, Some(0));
    assert_eq!(snapshot.counts, vec![(SandboxStatus::Provisioning, 2)]);
    peer.change_quota(&owner, 2, None).await.unwrap();
    let (quota, _) = primary.read_quota(&owner).await.unwrap();
    assert_eq!(
        quota,
        SandboxQuotaOverride {
            revision: 3,
            limit: None
        }
    );
    assert!(matches!(
        primary.change_quota(&owner, 0, Some(3)).await,
        Err(StoreError::RevisionConflict { actual: 3, .. })
    ));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn sandbox_quotas_legacy_writers_and_global_or_visitor_ceilings_are_independent() {
    let (client, name) = database("quota_ceilings").await;
    let store = routed_store(&client, &name)
        .await
        .with_global_sandbox_limit(2);
    let owner = SubjectId::new("owner");
    let fence = doc! { "_id": owner.as_str() };
    // This is the complete pre-override owner row and the legacy writer's update.
    store
        .sandbox_admissions
        .insert_one(doc! {
            "_id": owner.as_str(), "fence": 3_i64,
            "document_schema_version": crate::store::schema::DOCUMENT_SCHEMA_VERSION,
        })
        .await
        .unwrap();
    assert_eq!(
        store.read_quota(&owner).await.unwrap().0,
        SandboxQuotaOverride::default()
    );
    store.change_quota(&owner, 0, Some(u16::MAX)).await.unwrap();
    store
        .sandbox_admissions
        .update_one(fence, doc! { "$inc": { "fence": 1_i64 } })
        .await
        .unwrap();
    assert_eq!(
        store.read_quota(&owner).await.unwrap().0.limit,
        Some(u16::MAX)
    );
    store
        .admit_sandbox(create("owner", 0, SandboxOrigin::Manual))
        .await
        .unwrap();
    let mut visitor = create(
        "owner",
        1,
        SandboxOrigin::Trigger {
            launch_id: "visit-quota".into(),
        },
    );
    visitor.limit_class = SandboxLimitClass::Visitor;
    assert!(matches!(
        store.admit_sandbox(visitor).await,
        Err(SandboxStoreError::LimitReached {
            limit: 1,
            live: 1,
            ..
        })
    ));
    store
        .admit_sandbox(create("owner", 2, SandboxOrigin::Manual))
        .await
        .unwrap();
    assert!(matches!(
        store
            .admit_sandbox(create("owner", 3, SandboxOrigin::Manual))
            .await,
        Err(SandboxStoreError::GlobalCapacityReached)
    ));
    client.database(&name).drop().await.unwrap();
}
