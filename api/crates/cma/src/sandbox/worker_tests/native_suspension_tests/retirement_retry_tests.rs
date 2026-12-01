use super::*;

pub(super) async fn exercise_distinct_home_finality() {
    use crate::sandbox::native_retire::{
        RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
    };
    use crate::store::outbox_debts::{
        AttemptResult, ClaimOutcome, DebtPayload, HomeReleaseFinality, HomeReleaseTarget,
    };
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::{SandboxHome, SandboxNativePool, SandboxSupersededHome};
    use layer2_core::sandbox_shard_id;
    use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeScope};

    use mongodb::bson::doc;
    let client = mongodb::Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let database = client.database(&format!(
        "b5_distinct_homes_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let store = MongoSandboxStore::open(&client, database.name())
        .await
        .unwrap();
    let mut sandbox = Fixture::new().await.harness.create().await;
    let make_home = |reference: &str| {
        let mut home = SandboxHome::reserve(
            &sandbox.id,
            HomeVolumePolicy {
                mode: Default::default(),
                storage_class: "fixture-storage".into(),
                capacity_gib: 1,
                template_name: "fixture-template".into(),
                template_generation: "fixture-generation".into(),
            },
        )
        .unwrap();
        home.request.scope =
            Some(HomeVolumeScope::from_authority("fixture-store", &["fixture-scope"]).unwrap());
        home.bind(HomeVolumeReceipt {
            native_authority: None,
            volume_id: home.request.volume_id.clone(),
            request_sha256: home.request.computed_sha256(),
            storage_reference: reference.into(),
            storage_generation: "fixture-generation".into(),
        })
        .unwrap();
        Box::new(home)
    };
    let old = make_home("fixture-superseded");
    let policy = doc! {"mode": "native_vct_full_home_v2", "storage_class": "fixture-storage", "capacity_gib": 1};
    let reservation: layer3_adapter::agent_sandbox::NativePoolClaimRequest =
        mongodb::bson::deserialize_from_document(doc! {
            "home": {"sandbox_id": sandbox.id.as_str(), "volume_id": "fixture-current", "policy": &policy},
            "runtime_generation": 1_i64,
            "pool": {
                "name": "fixture-pool", "uid": "pool-uid", "template_name": "fixture-template",
                "template_uid": "template-uid", "config_sha256": "c".repeat(64),
                "spec": {"image": {"uri": format!("example.invalid/runtime@sha256:{}", "a".repeat(64)),
                    "labels": {
                        "dev.chrono.cma.runtime-contract": layer3_adapter::RUNTIME_CONTRACT_VERSION.to_string(),
                        "dev.chrono.cma.runtime-bootstrap": layer3_adapter::runtime_versions::RUNTIME_BOOTSTRAP_VERSION_LABEL,
                        "dev.chrono.cma.home-layout": layer3_adapter::runtime_versions::RUNTIME_HOME_LAYOUT_VERSION,
                    }}, "cpu_millis": 1, "memory_mib": 1, "home": &policy},
                "pod_policy": {"service_account": "fixture-runtime", "image_pull_secrets": []},
            },
        }).unwrap();
    sandbox.lifecycle.home = Some(Box::new(SandboxHome {
        request: reservation.home.clone(),
        receipt: None,
        released: false,
        native_pool: Some(Box::new(SandboxNativePool {
            request: reservation,
            claim: None,
            cleanup: None,
            cleaned: false,
        })),
    }));
    sandbox.lifecycle.runtime_generation_high_water = 1;
    sandbox
        .lifecycle
        .superseded_homes
        .push(SandboxSupersededHome {
            restore_id: "fixture-restore".into(),
            home_identity: old.attachment().unwrap().identity().unwrap(),
            home: old,
            source_generation: 1,
            superseded_at: sandbox.created_at.clone(),
        });
    store.create_sandbox(sandbox.clone()).await.unwrap();
    let server_time = || async {
        database
            .run_command(doc! { "hello": 1 })
            .await
            .unwrap()
            .get_datetime("localTime")
            .unwrap()
            .timestamp_millis()
    };
    let admitted_at = server_time().await;
    let request = RetireRequest {
        sandbox_id: &sandbox.id,
        owner: &sandbox.owner,
        op_id: "fixture-retire",
        member: "fixture-member",
        now_ms: admitted_at,
    };
    let RetirementOutcome::Sealed(receipt) = store.seal_retirement(&request).await.unwrap() else {
        panic!("expected a seal for two distinct original homes");
    };
    let writer = store.outbox_debts();
    let mut due = writer
        .due_in(&[sandbox_shard_id(sandbox.id.as_str())], admitted_at, 10)
        .await
        .unwrap();
    assert_eq!(due.len(), 1);
    let candidate = due.pop().unwrap();
    let DebtPayload::HomeGroup(targets) = &candidate.payload else {
        panic!("expected one shared debt with both original home targets");
    };
    assert_eq!(targets.len(), 2);
    assert!(targets
        .iter()
        .any(|target| matches!(target, HomeReleaseTarget::Confirmed(_))));
    assert!(targets
        .iter()
        .any(|target| matches!(target, HomeReleaseTarget::Reservation(_))));
    let finality: Vec<_> = targets
        .iter()
        .cloned()
        .enumerate()
        .map(|(index, target)| {
            let observed = match &target {
                HomeReleaseTarget::Confirmed(_) => None,
                HomeReleaseTarget::Reservation(cleanup) => Some(cleanup.as_ref().clone()),
            };
            HomeReleaseFinality {
                target,
                evidence_id: format!("fixture-home-absence-{index}"),
                observed,
            }
        })
        .collect();
    let claimed_at = server_time().await;
    let ClaimOutcome::Claimed(claim) = writer
        .claim_in(
            &candidate,
            "fixture-worker",
            claimed_at,
            claimed_at + 60_000,
        )
        .await
        .unwrap()
    else {
        panic!("expected a payable home debt");
    };
    let target = RetireTarget {
        sandbox_id: &sandbox.id,
        owner: &sandbox.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    assert!(writer
        .finish_claim(
            &claim,
            AttemptResult::HomeGroupSettled {
                finality: finality[..1].to_vec()
            },
            claimed_at
        )
        .await
        .is_err());
    assert_eq!(
        store
            .publish_retirement(&target, claimed_at, Duration::from_secs(60))
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    writer
        .finish_claim(
            &claim,
            AttemptResult::HomeGroupSettled { finality },
            claimed_at,
        )
        .await
        .unwrap();
    assert!(matches!(
        store
            .publish_retirement(&target, claimed_at, Duration::from_secs(60))
            .await
            .unwrap(),
        RetirementPublication::Retired { .. }
    ));
    database.drop().await.unwrap();
}

#[tokio::test]
async fn retirement_after_lost_resume_response_deletes_the_same_crd_without_adopting_a_new_process()
{
    let fixture = Fixture::new().await;
    let created = fixture.harness.create().await;
    let mut now = start_time(&created);
    let active = fixture
        .drive(
            &created.id,
            &mut now,
            SandboxStatus::Active,
            &runtime_image(),
        )
        .await;
    let paused = fixture.pause(&active, &mut now).await;
    fixture
        .harness
        .store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
            paused.id.clone(),
            paused.owner.clone(),
            rfc3339_at(now),
            SandboxReviveCause::ExplicitRequest,
        ))
        .await
        .unwrap();
    fixture.backend.lose_resume.store(true, Ordering::SeqCst);
    for _ in 0..3 {
        now += Duration::from_secs(6);
        fixture.step(&paused.id, now, &runtime_image()).await;
    }
    let pending = fixture.harness.stored(&paused.id).await;
    assert!(matches!(
        pending.lifecycle.operation,
        Some(SandboxLifecycleOperation::Revive {
            phase: SandboxRevivePhase::RuntimeProvisioning,
            ..
        })
    ));
    assert!(fixture.backend.calls.snapshot().contains(&"resume".into()));
    let mut retiring = pending.clone();
    retiring.begin_retirement(rfc3339_at(now)).unwrap();
    fixture
        .harness
        .store
        .save_sandbox(pending.revision, retiring)
        .await
        .unwrap();
    let retired = fixture
        .drive(
            &paused.id,
            &mut now,
            SandboxStatus::Retired,
            &runtime_image(),
        )
        .await;
    assert!(retired.lifecycle.home.as_ref().unwrap().released);
    assert!(fixture
        .backend
        .calls
        .snapshot()
        .contains(&"delete-retained".into()));
}
