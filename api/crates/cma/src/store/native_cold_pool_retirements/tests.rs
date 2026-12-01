use super::*;
use crate::store::released_runtimes::MongoReleasedRuntimes;
use layer2_core::released_runtime::{ReleasedLane, ReleasedLaneRecord};

pub(crate) fn binding() -> NativePoolBinding {
    let plan = crate::warm_pools::tests::target().plan;
    NativePoolBinding {
        spec: plan.spec,
        pod_policy: plan.pod_policy,
        name: "pool-example".into(),
        uid: "pool-uid".into(),
        template_name: "template-example".into(),
        template_uid: "template-uid".into(),
        config_sha256: plan.config_sha256,
    }
}

pub(crate) fn released_native_home() -> (Document, NativePoolBinding) {
    use layer2_core::sandbox::SandboxStatus;
    use layer3_adapter::agent_sandbox::NativePoolCleanup;

    let (_, repaired, target, _, _) =
        crate::store::native_warm_pools::quarantined_retirement_fixture();
    let mut sandbox = super::super::sandboxes::read_sandbox(&repaired).unwrap();
    sandbox.status = SandboxStatus::Retired;
    sandbox.retired_at = Some(layer2_core::now_rfc3339());
    sandbox.runtime = None;
    let home = sandbox.lifecycle.home.as_mut().unwrap();
    let native = home.native_pool.as_mut().unwrap();
    native.cleanup = Some(NativePoolCleanup {
        request: native.request.clone(),
        claim: native.claim.clone(),
        members: vec![],
    });
    native.cleaned = true;
    home.released = true;
    (
        super::super::sandboxes::sandbox_document(&sandbox, 0).unwrap(),
        target.binding.unwrap(),
    )
}

pub(crate) fn change_released_home_receipt_claim(
    document: &mut Document,
    field: &str,
    value: &str,
) {
    document
        .get_document_mut("record")
        .unwrap()
        .get_document_mut("lifecycle")
        .unwrap()
        .get_document_mut("home")
        .unwrap()
        .get_document_mut("receipt")
        .unwrap()
        .get_document_mut("native_authority")
        .unwrap()
        .get_document_mut("claim")
        .unwrap()
        .insert(field, value);
}

async fn database() -> Database {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    client.database(&format!(
        "cma_cold_retirement_{}",
        uuid::Uuid::new_v4().simple()
    ))
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn cold_retirement_lease_takeover_resumes_exact_row_and_fences_predecessor() {
    let db = database().await;
    let writer = MongoColdPoolRetirements::open(&db, "test");
    let successor = MongoColdPoolRetirements::open(&db, "test");
    let first = writer.claim_sweep().await.unwrap().unwrap();
    assert!(successor.claim_sweep().await.unwrap().is_none());
    let binding = binding();
    let original = writer
        .claim_retirement(&first, &binding)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(original.phase, Phase::Marking);
    assert!(writer
        .record(&original, Phase::Removing, false)
        .await
        .unwrap());
    writer.advance(&first, Some(&binding.name)).await.unwrap();

    writer
        .rows
        .update_one(
            doc! {"_id": &first.id},
            doc! {"$set": {
                "lease_until": DateTime::from_millis(0), "due_at": DateTime::from_millis(0)
            }},
        )
        .await
        .unwrap();
    let second = successor.claim_sweep().await.unwrap().unwrap();
    assert!(second.generation > first.generation);
    assert_eq!(second.after_pool.as_deref(), Some(binding.name.as_str()));
    assert!(!writer.current(&first).await.unwrap());
    assert!(writer
        .claim_retirement(&first, &binding)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        successor
            .due(&second, 2, &MutationMode::AllEligible {})
            .await
            .unwrap(),
        std::slice::from_ref(&binding)
    );
    let resumed = successor
        .claim_retirement(&second, &binding)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(resumed.phase, Phase::Removing);
    assert_eq!(resumed.binding, binding);
    assert!(!writer
        .record(&original, Phase::Complete, false)
        .await
        .unwrap());
    assert!(successor
        .record(&resumed, Phase::Complete, false)
        .await
        .unwrap());
    assert!(successor
        .claim_retirement(&second, &binding)
        .await
        .unwrap()
        .is_none());

    let replacement = NativePoolBinding {
        uid: "replacement-pool".into(),
        ..binding
    };
    assert_eq!(
        successor
            .claim_retirement(&second, &replacement)
            .await
            .unwrap()
            .unwrap()
            .phase,
        Phase::Marking
    );
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn cold_retirement_checks_both_lanes_and_observes_target_adoption() {
    use super::dependencies::ReleaseHoldCause::{MissingRecord, RecentPromotion};

    let db = database().await;
    let store = MongoColdPoolRetirements::open(&db, "test");
    let lease = store.claim_sweep().await.unwrap().unwrap();
    let lanes = MongoReleasedRuntimes::open(&db, "test");
    let mut binding = binding();
    let old = binding.spec.image.uri.clone();
    let new = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    assert_eq!(
        store.release_evidence_hold(&lease, &binding).await.unwrap(),
        Some(Hold::ReleaseUnsettled(ReleaseUnsettled {
            agent: Some(MissingRecord),
            machine: Some(MissingRecord),
        }))
    );
    lanes
        .bootstrap(
            ReleasedLaneRecord::bootstrap(ReleasedLane::Agent, new, "2025-01-01T00:00:00Z")
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        store.release_evidence_hold(&lease, &binding).await.unwrap(),
        Some(Hold::ReleaseUnsettled(ReleaseUnsettled {
            agent: None,
            machine: Some(MissingRecord),
        }))
    );
    lanes
        .bootstrap(
            ReleasedLaneRecord::bootstrap(ReleasedLane::Machine, old, &layer2_core::now_rfc3339())
                .unwrap(),
        )
        .await
        .unwrap();
    binding.spec.cpu_millis = 4000;
    assert_eq!(
        store.durable_hold(&lease, &binding).await.unwrap(),
        Some(Hold::ReleaseSelected)
    );

    binding.spec.image.uri = format!("registry.example/runtime@sha256:{}", "c".repeat(64));
    assert_eq!(
        store.release_evidence_hold(&lease, &binding).await.unwrap(),
        Some(Hold::ReleaseUnsettled(ReleaseUnsettled {
            agent: None,
            machine: Some(RecentPromotion),
        }))
    );
    db.collection::<Document>(crate::store::released_runtimes::COLLECTION)
        .update_one(
            doc! {"record.lane":"machine"},
            doc! {"$set":{"record.active.promoted_at":"2025-01-01T00:00:00Z"}},
        )
        .await
        .unwrap();
    assert_eq!(store.durable_hold(&lease, &binding).await.unwrap(), None);
    let row = store
        .claim_retirement(&lease, &binding)
        .await
        .unwrap()
        .unwrap();
    assert!(store.record(&row, Phase::Removing, false).await.unwrap());
    db.collection::<Document>(super::super::native_warm_pools::COLLECTION)
        .insert_one(
            doc! {"_id":"late", "plan":{"deployment":"test","config_sha256":&binding.config_sha256},
            "target_replicas":0, "binding":{"uid":&binding.uid}},
        )
        .await
        .unwrap();
    assert_eq!(
        store.durable_hold(&lease, &binding).await.unwrap(),
        Some(Hold::Target)
    );
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn cold_retirement_identifies_each_unsettled_release_lane() {
    use super::dependencies::ReleaseHoldCause::{
        InvalidPromotionTimestamp, MissingRecord, RecentPromotion,
    };

    let db = database().await;
    let store = MongoColdPoolRetirements::open(&db, "test");
    let mut lease = store.claim_sweep().await.unwrap().unwrap();
    lease.lease_started_at = DateTime::parse_rfc3339_str("2025-01-01T00:02:00Z").unwrap();
    let lanes = MongoReleasedRuntimes::open(&db, "test");
    let binding = binding();
    let image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let settled = "2025-01-01T00:00:00Z";
    let recent = "2025-01-01T00:00:01Z";
    let invalid = "invalid";
    lanes
        .bootstrap(
            ReleasedLaneRecord::bootstrap(ReleasedLane::Machine, image.clone(), settled).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        store.release_evidence_hold(&lease, &binding).await.unwrap(),
        Some(Hold::ReleaseUnsettled(ReleaseUnsettled {
            agent: Some(MissingRecord),
            machine: None,
        }))
    );
    lanes
        .bootstrap(ReleasedLaneRecord::bootstrap(ReleasedLane::Agent, image, settled).unwrap())
        .await
        .unwrap();
    let rows = majority_collection::<Document>(&db, crate::store::released_runtimes::COLLECTION);
    for (agent_at, machine_at, agent, machine) in [
        (settled, settled, None, None),
        (invalid, settled, Some(InvalidPromotionTimestamp), None),
        (settled, invalid, None, Some(InvalidPromotionTimestamp)),
        (recent, settled, Some(RecentPromotion), None),
        (settled, recent, None, Some(RecentPromotion)),
        (
            invalid,
            recent,
            Some(InvalidPromotionTimestamp),
            Some(RecentPromotion),
        ),
    ] {
        for (lane, promoted_at) in [("agent", agent_at), ("machine", machine_at)] {
            let update = rows
                .update_one(
                    doc! {"record.lane": lane},
                    doc! {"$set": {"record.active.promoted_at": promoted_at}},
                )
                .await
                .unwrap();
            assert_eq!(update.matched_count, 1);
        }
        let expected = (agent.is_some() || machine.is_some())
            .then_some(Hold::ReleaseUnsettled(ReleaseUnsettled { agent, machine }));
        assert_eq!(
            store.release_evidence_hold(&lease, &binding).await.unwrap(),
            expected
        );
    }
    rows.update_one(
        doc! {"record.lane": "agent"},
        doc! {"$set": {"document_schema_version": 0_i64}},
    )
    .await
    .unwrap();
    assert!(matches!(
        store.release_evidence_hold(&lease, &binding).await,
        Err(StoreError::Unavailable(_))
    ));
    db.drop().await.unwrap();
}

#[path = "journal_tests.rs"]
mod journal;
