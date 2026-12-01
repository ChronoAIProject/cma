use super::*;

pub(super) async fn mongo() -> (mongodb::Database, crate::store::MongoSandboxStore) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
        .expect("CHRONO_TEST_MONGODB_URI must point at a disposable replica set");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!("cma_b5_{}", uuid::Uuid::new_v4().simple()));
    let store = crate::store::MongoSandboxStore::open(&client, database.name())
        .await
        .unwrap();
    (database, store)
}

pub(super) async fn exercise_retirement_commit_uncertainty() {
    use crate::sandbox::native_retire::{
        RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
    };
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::reviewed_retirement::ReviewedRetirementReceipt;
    use mongodb::bson::{doc, Document};
    use mongodb::options::ClientOptions;
    use mongodb::Client;

    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
        .expect("the B5 contract requires a disposable failpoint replica set");
    let admin = Client::with_uri_str(&uri).await.unwrap().database("admin");
    for committed in [false, true] {
        let name = format!("b5_commit_{}", uuid::Uuid::new_v4().simple());
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(name.clone());
        let client = Client::with_options(options).unwrap();
        let database = client.database(&name);
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let sandbox = Fixture::new().await.harness.create().await;
        store.create_sandbox(sandbox.clone()).await.unwrap();
        let parents = database.collection::<Document>("sandboxes");
        let parent = doc! { "_id": sandbox.id.as_str() };
        let before = parents.find_one(parent.clone()).await.unwrap().unwrap();
        let mut fault = doc! { "failCommands": ["commitTransaction"], "appName": &name };
        if committed {
            fault.insert(
                "writeConcernError",
                doc! {"code": 50_i32, "codeName": "MaxTimeMSExpired", "errmsg": "fixture lost commit acknowledgement"},
            );
        } else {
            fault.insert("errorCode", 50_i32);
            fault.insert("errorLabels", vec!["UnknownTransactionCommitResult"]);
        }
        let fail_commit =
            doc! { "configureFailPoint": "failCommand", "mode": { "times": 5_i32 }, "data": fault };
        admin.run_command(fail_commit.clone()).await.unwrap();
        let request = RetireRequest {
            sandbox_id: &sandbox.id,
            owner: &sandbox.owner,
            op_id: "fixture-ambiguous-retire",
            member: "fixture-member",
            now_ms: mongodb::bson::DateTime::now().timestamp_millis(),
        };
        let mut wakes = Vec::new();
        let result = store
            .seal_retirement_with_wake(&request, |id, seal| wakes.push((id.clone(), seal.clone())))
            .await;
        admin
            .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
            .await
            .unwrap();

        if committed {
            let RetirementOutcome::Sealed(receipt) = result.unwrap() else {
                panic!("majority read must confirm the fresh seal");
            };
            assert_eq!(
                wakes,
                vec![(
                    sandbox.id.clone(),
                    RetirementOutcome::Sealed(receipt.clone())
                )],
            );
            let replayed = RetirementOutcome::Replayed(receipt.clone());
            assert_eq!(
                store
                    .seal_retirement_with_wake(&request, |id, seal| {
                        wakes.push((id.clone(), seal.clone()))
                    })
                    .await
                    .unwrap(),
                replayed,
            );
            assert_eq!(wakes.len(), 2);
            assert_eq!(wakes[1], (sandbox.id.clone(), replayed.clone()));

            let reviewed = ReviewedRetirementReceipt {
                batch_sha256: "a".repeat(64),
                member_sha256: "b".repeat(64),
                guard_sha256: "c".repeat(64),
                sandbox_id: sandbox.id.clone(),
                accepted_revision: sandbox.revision + 1,
                event_sequence: 1,
            };
            assert_eq!(
                store
                    .confirm_retirement_seal(replayed.clone(), Some(&reviewed))
                    .await
                    .unwrap(),
                None,
            );
            parents.update_one(parent.clone(), doc! { "$set": {
                "reviewed_retirement_v1": mongodb::bson::serialize_to_document(&reviewed).unwrap(),
            }}).await.unwrap();
            assert_eq!(
                store
                    .confirm_retirement_seal(replayed.clone(), Some(&reviewed))
                    .await
                    .unwrap(),
                Some(replayed.clone()),
            );
            let mut another_batch = reviewed.clone();
            another_batch.batch_sha256 = "d".repeat(64);
            assert_eq!(
                store
                    .confirm_retirement_seal(replayed.clone(), Some(&another_batch))
                    .await
                    .unwrap(),
                None,
            );
            assert_unqualified_retirement_readback(
                &store, &parents, &request, &reviewed, &replayed,
            )
            .await;
            let target = RetireTarget {
                sandbox_id: &sandbox.id,
                owner: &sandbox.owner,
                op_id: &receipt.op_id,
                write_fence: receipt.op_fence,
            };
            admin.run_command(fail_commit.clone()).await.unwrap();
            let published = store
                .publish_retirement(&target, request.now_ms, Duration::from_secs(60))
                .await;
            admin
                .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
                .await
                .unwrap();
            assert!(matches!(
                published.unwrap(),
                RetirementPublication::Retired { .. }
            ));
            assert!(matches!(
                store
                    .seal_retirement_with_wake(&request, |_, _| panic!("terminal seal woke outbox"))
                    .await
                    .unwrap(),
                RetirementOutcome::Retired { .. }
            ));
            assert!(matches!(
                store
                    .confirm_retirement_seal(replayed.clone(), Some(&reviewed))
                    .await
                    .unwrap(),
                Some(RetirementOutcome::Retired { .. })
            ));
            assert_unqualified_retirement_readback(
                &store, &parents, &request, &reviewed, &replayed,
            )
            .await;
        } else {
            assert!(result.is_err());
            assert!(wakes.is_empty());
            assert_eq!(parents.find_one(parent).await.unwrap().unwrap(), before);
        }
        assert_reviewed_retirement_wakes(store, &admin, fail_commit, committed).await;
        database.drop().await.unwrap();
    }
}

async fn assert_reviewed_retirement_wakes(
    store: crate::store::MongoSandboxStore,
    admin: &mongodb::Database,
    fail_commit: mongodb::bson::Document,
    committed: bool,
) {
    use crate::sandbox::native_retire::{RetireTarget, RetirementOutcome, RetirementPublication};
    use crate::sandbox::worker_tests::retirement_checkpoint_tests::settle_single_retirement_home;
    use layer2_core::sandbox::reviewed_retirement::ReviewedRetirementOutcome;
    use mongodb::bson::{doc, DateTime};
    use std::sync::{Arc, Mutex};

    const NOW: &str = "2026-09-19T00:00:00Z";
    let store = Arc::new(store);
    let mut member = store
        .seed_native_retirement_fixture("sbx_reviewed_uncertain")
        .await;
    assert!(member.validate(NOW));
    let wakes = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&wakes);
    let reviewed = store.reviewed_retirement_with_wake(move |id, outcome| {
        recorded.lock().unwrap().push((id.clone(), outcome.clone()));
    });
    admin.run_command(fail_commit).await.unwrap();
    let uncertain = reviewed.admit_reviewed_retirement(&member, NOW).await;
    admin
        .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
        .await
        .unwrap();
    let accepted = if committed {
        uncertain.unwrap()
    } else {
        assert!(uncertain.is_err());
        assert!(wakes.lock().unwrap().is_empty());
        assert_eq!(
            reviewed
                .reviewed_retirement_receipt(
                    &member.sandbox_id,
                    &member.batch_sha256,
                    &member.member_sha256,
                )
                .await
                .unwrap(),
            None
        );
        member = store
            .seed_native_retirement_fixture("sbx_reviewed_fresh")
            .await;
        reviewed
            .admit_reviewed_retirement(&member, NOW)
            .await
            .unwrap()
    };
    assert!(matches!(accepted, ReviewedRetirementOutcome::Accepted(_)));
    let first_wake = wakes.lock().unwrap().as_slice().to_vec();
    let [(woken_id, seal)] = first_wake.as_slice() else {
        panic!("expected exactly one reviewed retirement wake");
    };
    assert_eq!(woken_id, &member.sandbox_id);
    assert!(matches!(
        (committed, seal),
        (true, RetirementOutcome::Replayed(_)) | (false, RetirementOutcome::Sealed(_))
    ));
    let receipt = seal.receipt();
    assert_eq!(
        reviewed
            .admit_reviewed_retirement(&member, NOW)
            .await
            .unwrap(),
        accepted
    );
    assert_eq!(
        *wakes.lock().unwrap(),
        [
            first_wake[0].clone(),
            (
                member.sandbox_id.clone(),
                RetirementOutcome::Replayed(receipt.clone()),
            )
        ]
    );

    let now_ms = DateTime::now().timestamp_millis();
    settle_single_retirement_home(&store, &member.sandbox_id, now_ms).await;
    let target = RetireTarget {
        sandbox_id: &member.sandbox_id,
        owner: &member.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    assert!(matches!(
        store
            .publish_retirement(&target, now_ms, Duration::from_secs(60))
            .await
            .unwrap(),
        RetirementPublication::Retired { .. }
    ));
    assert_eq!(
        reviewed
            .admit_reviewed_retirement(&member, NOW)
            .await
            .unwrap(),
        accepted
    );
    assert_eq!(wakes.lock().unwrap().len(), 2);
}

async fn assert_unqualified_retirement_readback(
    store: &crate::store::MongoSandboxStore,
    parents: &mongodb::Collection<mongodb::bson::Document>,
    request: &crate::sandbox::native_retire::RetireRequest<'_>,
    reviewed: &layer2_core::sandbox::reviewed_retirement::ReviewedRetirementReceipt,
    outcome: &crate::sandbox::native_retire::RetirementOutcome,
) {
    use mongodb::bson::{doc, serialize_to_document};
    let filter = doc! { "_id": reviewed.sandbox_id.as_str() };
    let parent = parents.find_one(filter.clone()).await.unwrap().unwrap();
    let status = parent.get_str("status").unwrap();
    let receipt = serialize_to_document(reviewed).unwrap();
    parents
        .update_one(
            filter.clone(),
            doc! {
                "$set": { "reviewed_retirement_v1": [&receipt] }
            },
        )
        .await
        .unwrap();
    assert!(parents
        .find_one(doc! {
            "_id": reviewed.sandbox_id.as_str(), "reviewed_retirement_v1": &receipt,
        })
        .await
        .unwrap()
        .is_some());
    assert!(store
        .confirm_retirement_seal(outcome.clone(), Some(reviewed))
        .await
        .is_err());
    parents
        .update_one(
            filter.clone(),
            doc! {
                "$set": { "reviewed_retirement_v1": &receipt, "record.status": "active" }
            },
        )
        .await
        .unwrap();
    for expected in [None, Some(reviewed)] {
        assert!(store
            .confirm_retirement_seal(outcome.clone(), expected)
            .await
            .is_err());
    }
    let updated_at = parent.get_str("updated_at").unwrap();
    parents
        .update_one(
            filter.clone(),
            doc! { "$set": { "record.status": status, "updated_at": format!("{updated_at}-invalid") } },
        )
        .await
        .unwrap();
    assert!(store
        .seal_retirement_with_wake(request, |_, _| panic!(
            "corrupt retirement replay woke outbox"
        ))
        .await
        .is_err());
    if status == "retired" {
        let target = crate::sandbox::native_retire::RetireTarget {
            sandbox_id: &outcome.receipt().sandbox_id,
            owner: &outcome.receipt().owner,
            op_id: &outcome.receipt().op_id,
            write_fence: outcome.receipt().op_fence,
        };
        assert!(store
            .publish_retirement(&target, request.now_ms, Duration::from_secs(60))
            .await
            .is_err());
    }
    parents
        .update_one(
            filter,
            doc! {
                "$set": { "updated_at": updated_at }
            },
        )
        .await
        .unwrap();
}

pub(super) fn confirmed_home(
    sandbox_id: &SandboxId,
    reference: &str,
) -> Box<layer2_core::sandbox::SandboxHome> {
    use layer2_core::sandbox::SandboxHome;
    use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeScope};

    let mut home = SandboxHome::reserve(
        sandbox_id,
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
}

pub(super) async fn exercise_distinct_home_finality() {
    use crate::sandbox::native_retire::{
        RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
    };
    use crate::store::outbox_debts::{
        AttemptError, AttemptResult, ClaimOutcome, DebtPayload, HomeReleaseFinality,
        HomeReleaseTarget,
    };
    use layer2_core::sandbox::{SandboxHome, SandboxNativePool, SandboxSupersededHome};
    use layer2_core::sandbox_shard_id;

    use mongodb::bson::{doc, Document};
    let (database, store) = mongo().await;
    let mut sandbox = Fixture::new().await.harness.create().await;
    let old = confirmed_home(&sandbox.id, "fixture-superseded");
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
    let target = RetireTarget {
        sandbox_id: &sandbox.id,
        owner: &sandbox.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let assert_blocked = || async {
        assert_eq!(
            store
                .publish_retirement(&target, server_time().await, Duration::from_secs(60))
                .await
                .unwrap(),
            RetirementPublication::Pending
        );
        assert!(!store.check_retirement_removal(&target, None).await.unwrap());
    };
    let debts = database.collection::<Document>("outbox_debts");
    let filter = doc! { "_id": &candidate.debt_key };
    let pending = debts.find_one(filter.clone()).await.unwrap().unwrap();
    assert_eq!(pending.get_str("status").unwrap(), "pending");
    assert_blocked().await;

    assert_eq!(
        debts
            .delete_one(filter.clone())
            .await
            .unwrap()
            .deleted_count,
        1
    );
    assert_blocked().await;
    debts.insert_one(pending.clone()).await.unwrap();

    let claim_home = async |member: &str| {
        let now = server_time().await;
        let ClaimOutcome::Claimed(claim) = writer
            .claim_in(&candidate, member, now, now + 60_000)
            .await
            .unwrap()
        else {
            panic!("expected a payable home debt");
        };
        (claim, now)
    };
    let (claim, failed_at) = claim_home("fixture-proof-unavailable").await;
    writer
        .finish_claim(
            &claim,
            AttemptResult::DeadLetter {
                error: AttemptError::ProofUnavailable,
            },
            failed_at,
        )
        .await
        .unwrap();
    let dead = debts.find_one(filter.clone()).await.unwrap().unwrap();
    assert_eq!(dead.get_str("status").unwrap(), "dead_letter");
    assert_blocked().await;

    // Restore the exact fixture row to exercise qualified settlement independently.
    assert_eq!(
        debts
            .replace_one(filter.clone(), pending)
            .await
            .unwrap()
            .matched_count,
        1
    );
    let (claim, claimed_at) = claim_home("fixture-proof-available").await;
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
    assert_blocked().await;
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
    assert!(store.check_retirement_removal(&target, None).await.unwrap());
    let original = debts.find_one(filter.clone()).await.unwrap().unwrap();
    debts
        .update_one(
            filter.clone(),
            doc! { "$unset": { "settlement.home_group_finality": "" } },
        )
        .await
        .unwrap();
    assert!(!store.check_retirement_removal(&target, None).await.unwrap());
    debts.replace_one(filter, original).await.unwrap();
    assert!(store.check_retirement_removal(&target, None).await.unwrap());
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
    assert_eq!(pending.status, SandboxStatus::Reviving);
    assert!(
        pending.runtime.is_none(),
        "the lost resume has not published a replacement runtime"
    );
    assert_eq!(
        pending.operation_lease().unwrap().op_kind,
        layer2_core::sandbox::lifecycle::MajorOpKind::ReviveSandbox
    );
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
