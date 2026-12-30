//! Per-owner limits survive independent managers and fresh process state.
use super::*;
use crate::store::sandbox_admission::atomic_create::retirement_slot_release;
use layer2_core::profiles::PublicValueTestScanner;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use mongodb::bson::Bson;

fn retire_fixture(sandbox: &mut layer2_core::sandbox::Sandbox) {
    let lease = ActiveOpLease::successor(
        sandbox.operation_lease(),
        format!("fixture-retire:{}", sandbox.id),
        MajorOpKind::RetireSandbox,
        "fixture".into(),
        (layer2_core::seconds_from_rfc3339(NOW).unwrap() * 1_000) as i64,
    )
    .unwrap();
    sandbox.begin_retirement(NOW.into(), lease).unwrap();
}

pub(in crate::store) async fn routed_store(client: &Client, name: &str) -> MongoSandboxStore {
    use crate::store::default_profiles::DefaultProfileSpec;
    use layer2_core::profiles::{ProfileCapacityBounds, ThinkingEffort};

    let profiles = crate::store::MongoProfileStore::open(client, name)
        .await
        .unwrap();
    profiles
        .seed_default_profiles(
            &DefaultProfileSpec {
                cpu_millis: 1_000,
                memory_mib: 1_024,
                agent_model: "fixture-model".into(),
                agent_effort: ThinkingEffort::High,
            },
            ProfileCapacityBounds {
                min_cpu_millis: 100,
                max_cpu_millis: 8_000,
                min_memory_mib: 128,
                max_memory_mib: 16_384,
            },
            &PublicValueTestScanner([]),
        )
        .await
        .unwrap();
    let store = MongoSandboxStore::open(client, name).await.unwrap();
    store.install_sandbox_admission_routing_fixture().unwrap();
    store
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn one_settled_retirement_slot_is_reused_once_across_managers() {
    for debt in [
        RetirementDebt::Missing,
        RetirementDebt::Empty,
        RetirementDebt::Outstanding,
    ] {
        exercise_retirement_admission(debt).await;
    }
}

#[derive(Clone, Copy)]
enum RetirementDebt {
    Missing,
    Empty,
    Outstanding,
}

async fn exercise_retirement_admission(debt: RetirementDebt) {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::{SandboxHome, SandboxLifecycleResult, SandboxStatus};

    let (client, name) = database("owner_retirement_slot").await;
    let left = routed_store(&client, &name).await;
    let right = routed_store(&client, &name).await;
    let release_expected = !matches!(debt, RetirementDebt::Outstanding);
    for i in 0..2 {
        let id = format!("sbx_outgoing_{i}");
        let SandboxAdmissionResult::Created(mut parent) = left
            .admit_sandbox(admission(&id, &format!("launch-outgoing-{i}"), 2))
            .await
            .unwrap()
        else {
            panic!("expected new Sandbox");
        };
        let previous = parent.revision;
        let lease = ActiveOpLease::successor(
            parent.operation_lease(),
            format!("retire-outgoing-{i}"),
            MajorOpKind::RetireSandbox,
            "retirement-fixture".into(),
            mongodb::bson::DateTime::parse_rfc3339_str(NOW)
                .unwrap()
                .timestamp_millis(),
        )
        .unwrap();
        parent
            .transition(SandboxStatus::Retiring, NOW.into(), None)
            .unwrap();
        parent.hydrate_operation_lease(Some(lease.clone()));
        if i == 0 {
            let mut home = SandboxHome::reserve(
                &parent.id,
                layer3_adapter::HomeVolumePolicy {
                    mode: Default::default(),
                    storage_class: "storage".into(),
                    capacity_gib: 64,
                    template_name: "empty".into(),
                    template_generation: "seed-generation".into(),
                },
            )
            .unwrap();
            home.released = true;
            parent.lifecycle.home = Some(Box::new(home));
            if !release_expected {
                parent
                    .credential
                    .queue_revoke("fixture-key".into(), NOW.into());
            }
        } else {
            assert!(!parent.retirement_released_owner_slot());
        }
        let mut fields = crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap();
        fields.insert(
            "op_lease",
            mongodb::bson::serialize_to_document(&lease).unwrap(),
        );
        fields.insert("owner_slot_released", i == 0 && release_expected);
        let changed = left
            .sandboxes
            .update_one(
                doc! {"_id": &id, "revision": i64::try_from(previous).unwrap()},
                doc! {"$set": fields},
            )
            .await
            .unwrap();
        assert_eq!(changed.modified_count, 1);
    }
    if matches!(debt, RetirementDebt::Missing) {
        assert_eq!(
            left.sandboxes
                .update_one(
                    doc! {"_id": "sbx_outgoing_0"},
                    doc! {"$unset": {"record.credential.revoke_debt": ""}},
                )
                .await
                .unwrap()
                .modified_count,
            1,
        );
    }
    let retained = right
        .get_sandbox(&SandboxId("sbx_outgoing_0".into()))
        .await
        .unwrap()
        .unwrap();
    let lifecycle =
        SandboxLifecycleResult::observe(&retained, Some(NOW), std::time::SystemTime::now(), true)
            .unwrap();
    let lease = retained.operation_lease().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::RetireSandbox);
    assert_eq!(lease.op_id, "retire-outgoing-0");
    assert_eq!(lifecycle.owner_slot_released, Some(release_expected));
    if release_expected {
        assert_eq!(
            left.sandboxes
                .update_one(doc! {"_id": "sbx_outgoing_0"}, retirement_slot_release(),)
                .await
                .unwrap()
                .modified_count,
            1,
        );
    }

    let owner = SubjectId::new("owner");
    let snapshot = right.owner_capacity(&owner).await.unwrap();
    let released = u64::from(release_expected);
    assert_eq!(snapshot.counts, [(SandboxStatus::Retiring, 2 - released)]);
    assert_eq!(snapshot.retiring_released, released);
    let (a, b) = tokio::join!(
        left.admit_sandbox(admission("sbx_replacement_a", "launch-replacement-a", 2)),
        right.admit_sandbox(admission("sbx_replacement_b", "launch-replacement-b", 2)),
    );
    let results = [a, b];
    assert_eq!(
        results
            .iter()
            .filter(|value| matches!(value, Ok(SandboxAdmissionResult::Created(_))))
            .count(),
        usize::from(release_expected)
    );
    assert_eq!(
        results
            .iter()
            .filter(|value| matches!(
                value,
                Err(SandboxStoreError::LimitReached { limit: 2, live: 2, usage })
                    if usage.retiring_charged == 2 - released && usage.retiring_released == released
            ))
            .count(),
        2 - usize::from(release_expected),
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn retirement_reuses_scalar_slot_release_before_external_settlement() {
    use layer2_core::sandbox::SandboxStatus;

    let (client, name) = database("owner_unsettled_retirement_slot").await;
    let store = routed_store(&client, &name).await;
    let id = "sbx_outgoing_unsettled";
    let SandboxAdmissionResult::Created(mut parent) = store
        .admit_sandbox(admission(id, "launch-outgoing", 1))
        .await
        .unwrap()
    else {
        panic!("expected new Sandbox");
    };
    let previous = parent.revision;
    retire_fixture(&mut parent);
    parent
        .credential
        .queue_revoke("fixture-key".into(), NOW.into());
    assert!(!parent.retirement_released_owner_slot());
    store.save_sandbox(previous, parent).await.unwrap();

    let owner = SubjectId::new("owner");
    let release = doc! {"$set": {"owner_slot_released": [true]}};
    store
        .sandboxes
        .update_one(doc! {"_id": id}, release)
        .await
        .unwrap();
    let snapshot = store.owner_capacity(&owner).await.unwrap();
    assert_eq!(snapshot.counts, [(SandboxStatus::Retiring, 1)]);
    assert_eq!(snapshot.retiring_released, 0);
    assert!(matches!(
        store
            .admit_sandbox(admission("sbx_replacement", "launch-replacement", 1))
            .await,
        Err(SandboxStoreError::LimitReached { usage, .. })
            if usage.retiring_charged == 1 && usage.retiring_released == 0
    ));

    store
        .sandboxes
        .update_one(doc! {"_id": id}, retirement_slot_release())
        .await
        .unwrap();
    let snapshot = store.owner_capacity(&owner).await.unwrap();
    assert!(snapshot.counts.is_empty());
    assert_eq!(snapshot.retiring_released, 1);
    assert!(matches!(
        store
            .admit_sandbox(admission("sbx_replacement", "launch-replacement", 1))
            .await,
        Ok(SandboxAdmissionResult::Created(_))
    ));
    let released = store
        .sandboxes
        .find_one(doc! {"_id": id})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        released
            .get_document("quota_release_acknowledgement")
            .unwrap(),
        &doc! {"origin_fence": 1_i64, "op_id": "fixture-retire"}
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn owner_physical_ceiling_releases_only_after_storage_finality() {
    let (client, name) = database("owner_physical_ceiling").await;
    let store = routed_store(&client, &name).await;
    let ids = [
        "sbx_over_ceiling_0",
        "sbx_over_ceiling_1",
        "sbx_over_ceiling_2",
    ];
    for id in ids {
        let SandboxAdmissionResult::Created(mut sandbox) =
            store.admit_sandbox(admission(id, id, 2)).await.unwrap()
        else {
            panic!("each original Sandbox has its own admission");
        };
        let revision = sandbox.revision;
        retire_fixture(&mut sandbox);
        sandbox.lifecycle.home = Some(Box::new(
            layer2_core::sandbox::SandboxHome::reserve(
                &sandbox.id,
                layer3_adapter::HomeVolumePolicy {
                    mode: Default::default(),
                    storage_class: "fixture-storage".into(),
                    capacity_gib: 64,
                    template_name: "fixture-template".into(),
                    template_generation: "fixture-generation".into(),
                },
            )
            .unwrap(),
        ));
        store.save_sandbox(revision, sandbox).await.unwrap();
        store
            .sandboxes
            .update_one(doc! {"_id": id}, retirement_slot_release())
            .await
            .unwrap();
    }

    let owner = SubjectId::new("owner");
    let replacement = || admission("sbx_new_home", "replacement-home", 1);
    assert!(store
        .owner_capacity(&owner)
        .await
        .unwrap()
        .counts
        .is_empty());
    assert!(matches!(
        store.admit_sandbox(replacement()).await,
        Err(SandboxStoreError::GlobalCapacityReached)
    ));
    for id in &ids[..2] {
        // Simulate the exact finality publication while the account remains
        // above its new limit. Admission must not make progress until both close.
        assert_eq!(
            store
                .sandboxes
                .update_one(
                    doc! {"_id": id, "status": "retiring", "record.lifecycle.home.released": false},
                    doc! {"$set": {"record.lifecycle.home.released": true}},
                )
                .await
                .unwrap()
                .modified_count,
            1
        );
        if id == &ids[0] {
            assert!(matches!(
                store.admit_sandbox(replacement()).await,
                Err(SandboxStoreError::GlobalCapacityReached)
            ));
        }
    }
    assert!(matches!(
        store.admit_sandbox(replacement()).await,
        Ok(SandboxAdmissionResult::Created(_))
    ));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn two_clients_enforce_three_sandboxes_per_owner_without_splitting_capacity() {
    let (client, name) = database("owner_three_replicas").await;
    let peer = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let left = routed_store(&client, &name).await;
    let right = routed_store(&peer, &name).await;
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(12));
    let results = futures_util::future::join_all((0..12).map(|index| {
        let store = if index % 2 == 0 {
            left.clone()
        } else {
            right.clone()
        };
        let barrier = barrier.clone();
        async move {
            let request = admission(
                &format!("sbx_owner_{index}"),
                &format!("launch-owner-{index}"),
                3,
            );
            barrier.wait().await;
            (request.clone(), store.admit_sandbox(request).await)
        }
    }))
    .await;
    let mut accepted = Vec::new();
    let mut refused = 0;
    for (request, result) in results {
        match result {
            Ok(SandboxAdmissionResult::Created(value)) => accepted.push((request, value)),
            Err(SandboxStoreError::LimitReached {
                limit: 3, live: 3, ..
            }) => refused += 1,
            other => panic!("unexpected shared owner admission: {other:?}"),
        }
    }
    assert_eq!(accepted.len(), 3);
    assert_eq!(refused, 9);
    assert_eq!(
        right
            .sandboxes
            .count_documents(doc! { "owner": "owner" })
            .await
            .unwrap(),
        3
    );
    assert_eq!(
        right.sandbox_events.count_documents(doc! {}).await.unwrap(),
        3
    );
    let snapshot = right
        .owner_capacity(&SubjectId::new("owner"))
        .await
        .unwrap();
    assert_eq!(
        snapshot.counts,
        vec![(layer2_core::sandbox::SandboxStatus::Provisioning, 3)]
    );
    // A new manager sees retained admission receipts even at full capacity.
    let restarted = routed_store(&peer, &name).await;
    let debts = peer.database(&name).collection::<mongodb::bson::Document>(
        cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS,
    );
    for (request, value) in accepted {
        let lease = value.operation_lease().expect("confirmed create lease");
        assert_eq!(
            lease.op_kind,
            layer2_core::sandbox::lifecycle::MajorOpKind::ProvisionSandbox
        );
        assert_eq!(lease.op_fence, 1);
        assert_eq!(lease.deadline_at_ms - lease.lease_until_ms, 115_000);
        assert_eq!(lease.owner_member, "fixture-member");
        let tree = lease.effect_keys(value.id.as_str());
        let key = tree.compensation_debt_key(layer2_core::CompensationDebtKind::CredentialRevoke);
        let guard = debts.find_one(doc! {"_id": key}).await.unwrap().unwrap();
        assert_eq!(guard.get_str("owner_id").unwrap(), value.owner.as_str());
        assert_eq!(guard.get_str("sandbox_id").unwrap(), value.id.as_str());
        assert_eq!(guard.get_str("status").unwrap(), "guard_pending");
        assert_eq!(guard.get_i64("op_fence").unwrap(), 1);
        let (first, second) = tokio::join!(
            left.admit_sandbox(request.clone()),
            restarted.admit_sandbox(request)
        );
        let admitted = SandboxAdmissionResult::Existing(value);
        assert_eq!(first.unwrap(), admitted);
        assert_eq!(second.unwrap(), admitted);
    }
    assert_eq!(debts.count_documents(doc! {}).await.unwrap(), 3);
    assert!(matches!(
        restarted
            .admit_sandbox(admission("sbx_fourth", "launch-fourth", 3))
            .await,
        Err(SandboxStoreError::LimitReached {
            limit: 3,
            live: 3,
            ..
        })
    ));
    // Another owner's allowance remains independently available on either pod.
    let mut other = sandbox("sbx_other_owner", "launch-other-owner");
    other.owner = SubjectId("other-owner".into());
    other.name = "other".into();
    let other = SandboxAdmission::new(
        other,
        SandboxAdmissionName::Allocate("other".into()),
        3,
        NOW.into(),
    )
    .unwrap();
    assert!(matches!(
        left.admit_sandbox(other).await.unwrap(),
        SandboxAdmissionResult::Created(_)
    ));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn capacity_snapshot_counts_retiring_excludes_retired_and_refuses_corrupt_facts() {
    let (client, name) = database("owner_capacity").await;
    let store = routed_store(&client, &name).await;
    for (index, status) in [
        "active", "paused", "failed", "rotating", "retiring", "retired",
    ]
    .iter()
    .enumerate()
    {
        let id = format!("sbx_capacity_{index}");
        store
            .admit_sandbox(admission(&id, &format!("launch-capacity-{index}"), 10))
            .await
            .unwrap();
        let retired = if *status == "retired" {
            Bson::String(NOW.into())
        } else {
            Bson::Null
        };
        store.sandboxes.update_one(doc! {"_id": &id}, doc! {"$set": {
            "status": status, "record.status": status, "retired_at": &retired, "record.retired_at": retired
        }}).await.unwrap();
    }
    let owner = SubjectId::new("owner");
    let snapshot = store.owner_capacity(&owner).await.unwrap();
    assert_eq!(
        snapshot.counts.iter().map(|(_, count)| count).sum::<u64>(),
        5
    );
    assert!(snapshot
        .counts
        .contains(&(layer2_core::sandbox::SandboxStatus::Retiring, 1)));
    assert!(store
        .owner_capacity(&SubjectId::new("other"))
        .await
        .unwrap()
        .counts
        .is_empty());
    for fields in [
        doc! {"status":"unknown", "record.status":"unknown"},
        doc! {"status":"retired", "record.status":"retired"},
        doc! {"status":"active", "record.status":"paused"},
        doc! {"status":"active", "record.status":"active", "document_schema_version": 99_i64},
    ] {
        store
            .sandboxes
            .update_one(doc! {"_id":"sbx_capacity_0"}, doc! {"$set":fields})
            .await
            .unwrap();
        assert!(matches!(
            store.owner_capacity(&owner).await,
            Err(SandboxStoreError::Corrupt(_))
        ));
    }
    client.database(&name).drop().await.unwrap();
}
