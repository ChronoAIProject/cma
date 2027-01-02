use super::*;
use crate::sandbox::binding_lifecycle_test_support::WorkspaceWorker;
use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::store::agent_receiver_pause::pause_receipt_sha256;
use crate::store::sandbox_mongo::{commit_transaction, CommitOutcome};
use crate::store::sandbox_mongo_integration_tests::released_runtime_revival_tests::retained_sandbox;
use crate::store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests::stage_pause;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use std::time::SystemTime;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn replaced_runtime_settles_its_pinned_workspace_once() {
    exercise_replacement(StopFixture::Pause).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn unknown_displacement_commit_reads_the_interruption_at_the_original_time() {
    exercise_replacement(StopFixture::PauseWithUnknownCommit).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn legacy_initialization_uses_the_pause_retained_by_revive() {
    exercise_replacement(StopFixture::LegacyPause).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn legacy_initialization_without_any_exact_stop_stays_preparing() {
    exercise_replacement(StopFixture::LegacyUnknown).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn runtime_loss_resume_retains_the_original_workspace_stop() {
    exercise_replacement(StopFixture::RuntimeLoss).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn recorded_replacement_for_another_boot_cannot_settle_the_workspace() {
    exercise_replacement(StopFixture::ForeignReplacement).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn recorded_pause_for_another_owner_cannot_settle_the_workspace() {
    exercise_replacement(StopFixture::ForeignOwner).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn recorded_pause_for_another_boot_cannot_settle_the_workspace() {
    exercise_replacement(StopFixture::ForeignPause).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn recorded_runtime_loss_with_another_resume_cannot_settle_the_workspace() {
    exercise_replacement(StopFixture::ForeignResume).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn freshly_observed_replacement_requires_a_different_pod() {
    exercise_replacement(StopFixture::RepeatedPod).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn freshly_observed_replacement_settles_only_against_the_locked_parent() {
    exercise_replacement(StopFixture::FreshReplacement).await;
    exercise_replacement(StopFixture::ChangedParent).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn interruption_readback_requires_one_exact_document() {
    use crate::store::work_publication::workspace::displacement::read_interruption;

    let (client, name) = database("workspace_interruption_readback").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let parent = sandbox("sbx_workspace_interruption_readback");
    store.create_sandbox(parent.clone()).await.unwrap();
    let mut failed = workspace(&parent, "wks_workspace_interruption_readback", "project");
    failed
        .transition(
            WorkspaceStatus::Failed,
            NOW.into(),
            Some(TypedFailure {
                class: "workspace_initialization_interrupted".into(),
                detail: "The Sandbox Runtime stopped during Workspace initialization".into(),
            }),
        )
        .unwrap();
    store
        .workspaces
        .insert_one(crate::store::workspaces::workspace_document(&failed).unwrap())
        .await
        .unwrap();
    let failed = store.get_workspace(&failed.id).await.unwrap().unwrap();
    let receipt = doc! {"lease": {"op_fence": 2_i64}, "stop": {"originating_fence": 1_i64}};
    assert!(!read_interruption(&store, &failed, &receipt).await.unwrap());

    let changed_lease = doc! {"lease": {"op_fence": 3_i64}, "stop": {"originating_fence": 1_i64}};
    let samples = [
        (Bson::Array(vec![Bson::Document(receipt.clone())]), false),
        (Bson::Document(changed_lease), false),
        (Bson::Document(receipt.clone()), true),
    ];
    let field = "workspace_initialization_interrupted_v1";
    for (stored, accepted) in samples {
        let update = store
            .workspaces
            .update_one(
                doc! {"_id": failed.id.as_str()},
                doc! {"$set": {(field): stored}},
            )
            .await
            .unwrap();
        assert_eq!(update.matched_count, 1);
        assert_eq!(
            read_interruption(&store, &failed, &receipt).await.unwrap(),
            accepted
        );
    }
    let mut other_aggregate = failed.clone();
    other_aggregate.revision += 1;
    assert!(!read_interruption(&store, &other_aggregate, &receipt)
        .await
        .unwrap());
    let events = store.sandbox_events(&parent.id, 0, 50).await.unwrap();
    assert!(!events.iter().any(|event| matches!(&event.kind,
        SandboxEventKind::WorkspaceFailed { workspace_id, .. } if workspace_id == &failed.id
    )));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn native_initialization_pins_the_pod_before_sending() {
    let (client, name) = database("workspace_native_initialization_capture").await;
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let parent = retained_sandbox("sbx_workspace_native_capture");
    store.create_sandbox(parent.clone()).await.unwrap();
    place_sandbox(&store, &parent).await;
    let parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();

    for legacy_pin in [false, true] {
        let (id, name) = if legacy_pin {
            ("wks_native_legacy_pin", "legacy")
        } else {
            ("wks_native_first_pin", "first")
        };
        let mut candidate = workspace(&parent, id, name);
        candidate.profile.digest =
            layer2_core::profiles::content_digest(&candidate.profile.content).unwrap();
        candidate.work.execution = Some(Default::default());
        let mut admission = workspace_admission(candidate.clone());
        admission.event_at = layer2_core::now_rfc3339();
        store.admit_workspace(admission).await.unwrap();
        let (worker, calls) = WorkspaceWorker::initialize_native_capture_fixture(
            store.clone(), store.workspaces.clone(), &parent, true,
        );
        assert!(matches!(
            worker.run_one(&candidate.id, SystemTime::now()).await,
            Err(SandboxStoreError::Unavailable(_)),
        ));
        assert!(calls.lock().unwrap().is_empty());
        let filter = doc! {"_id": candidate.id.as_str()};
        let row = store.workspaces.find_one(filter.clone()).await.unwrap().unwrap();
        assert!(!row.contains_key("workspace_effect_target"));
        assert!(!row.contains_key("workspace_effect_predecessor_pod_v1"));
        let mut update = doc! {
            "$set": {"op_lease.lease_until_ms": 0_i64, "work_lease_expires_at": Bson::Null},
            "$unset": {"record.work.lease": ""},
        };
        if legacy_pin {
            let lease: ActiveOpLease = mongodb::bson::deserialize_from_document(
                row.get_document("op_lease").unwrap().clone(),
            ).unwrap();
            let original_pin = crate::store::workspace_admission::commit::effect_runtime_target(
                &lease, &parent,
            ).unwrap();
            update.get_document_mut("$set").unwrap().insert("workspace_effect_target", original_pin);
        }
        store.workspaces.update_one(filter.clone(), update).await.unwrap();
        assert!(worker.run_one(&candidate.id, SystemTime::now()).await.unwrap());
        assert_eq!(calls.lock().unwrap().len(), 1);
        let row = store.workspaces.find_one(filter.clone()).await.unwrap().unwrap();
        let target = row.get_document("workspace_effect_target").unwrap().clone();
        let capture = row.get_document("workspace_effect_predecessor_pod_v1").unwrap().clone();
        let changed_uid = "fixture-other-pod";
        // Keep the exact target, member, boot, Home and operation and change only the Pod UID.
        let update = store.workspaces.update_one(filter.clone(), doc! {
            "$set": {
                "workspace_effect_predecessor_pod_v1.pod.pod_uid": changed_uid,
                "op_lease.lease_until_ms": 0_i64,
                "work_lease_expires_at": Bson::Null,
            },
            "$unset": {"record.work.lease": ""},
        }).await.unwrap();
        assert_eq!(update.modified_count, 1);
        assert_eq!(
            worker.run_one(&candidate.id, SystemTime::now()).await,
            Err(SandboxStoreError::Conflict),
        );
        assert_eq!(calls.lock().unwrap().len(), 1);
        let row = store.workspaces.find_one(filter.clone()).await.unwrap().unwrap();
        assert_eq!(row.get_document("workspace_effect_target").unwrap(), &target);
        assert_eq!(
            row.get_document("workspace_effect_predecessor_pod_v1").unwrap()
                .get_document("pod").unwrap().get_str("pod_uid").unwrap(),
            changed_uid,
        );

        store.workspaces.update_one(filter, doc! {
            "$set": {
                "workspace_effect_predecessor_pod_v1": capture,
                "op_lease.lease_until_ms": 0_i64,
                "work_lease_expires_at": Bson::Null,
            },
            "$unset": {"record.work.lease": ""},
        }).await.unwrap();
        assert!(worker.run_one(&candidate.id, SystemTime::now()).await.unwrap());
        assert_eq!(calls.lock().unwrap().len(), 2);
    }
    client.database(&name).drop().await.unwrap();
}

#[derive(Clone, Copy)]
enum StopFixture {
    Pause,
    PauseWithUnknownCommit,
    LegacyPause,
    LegacyUnknown,
    RuntimeLoss,
    ForeignReplacement,
    ForeignPause,
    ForeignOwner,
    ForeignResume,
    FreshReplacement,
    RepeatedPod,
    ChangedParent,
}

async fn exercise_replacement(fixture: StopFixture) {
    let (client, name) = database("workspace_stopped_initialization").await;
    let unknown = if matches!(fixture, StopFixture::PauseWithUnknownCommit) {
        Some(UnknownDisplacementCommit::new(&name).await)
    } else {
        None
    };
    let store_client = unknown.as_ref().map_or(&client, |unknown| &unknown.client);
    let store = Arc::new(MongoSandboxStore::open(store_client, &name).await.unwrap());
    let parent = retained_sandbox("sbx_pinned_workspace_runtime");
    store.create_sandbox(parent.clone()).await.unwrap();
    place_sandbox(&store, &parent).await;
    let mut candidate = workspace(&parent, "wks_pinned_workspace_runtime", "project");

    candidate.profile.digest =
        layer2_core::profiles::content_digest(&candidate.profile.content).unwrap();
    candidate.work.execution = Some(Default::default());
    let mut admission = workspace_admission(candidate.clone());
    admission.event_at = layer2_core::now_rfc3339();
    store.admit_workspace(admission).await.unwrap();
    let parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let (original, _, original_calls) =
        WorkspaceWorker::initialize_reply_loss_takeover_fixture(store.clone(), &parent);
    assert!(original
        .run_one(&candidate.id, SystemTime::now())
        .await
        .unwrap());
    let originating_fence = {
        let requests = original_calls.lock().unwrap();
        assert_eq!(requests.len(), 1);
        requests[0].provenance.as_ref().unwrap().originating_fence
    };
    let original_row = store
        .workspaces
        .find_one(doc! {"_id": candidate.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let original_target = original_row
        .get_document("workspace_effect_target")
        .unwrap();
    let original_lease = original_row.get_document("op_lease").unwrap();
    let pinned = store.get_workspace(&candidate.id).await.unwrap().unwrap();
    assert_eq!(pinned.status, WorkspaceStatus::Preparing);
    let binding = parent.runtime.as_ref().unwrap();
    let home = parent
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    let member = home.receipt.native_authority.as_ref().unwrap();
    let recorded = original_row
        .get_document("workspace_effect_predecessor_pod_v1")
        .unwrap();
    assert_eq!(recorded.get_str("operation").unwrap(), original_target.get_str("operation").unwrap());
    let captured_doc = recorded.get_document("pod").unwrap().clone();
    let captured: layer3_adapter::RetainedRuntimePod =
        mongodb::bson::deserialize_from_document(captured_doc.clone()).unwrap();
    assert_eq!(captured.member_uid, member.sandbox_uid);
    assert_eq!(captured.boot_id, binding.boot_id.as_deref().unwrap());
    assert_eq!(captured.home_identity, home.identity().unwrap());

    let shard = layer2_core::sandbox_shard_id(parent.id.as_str());
    let reviving = if matches!(
        fixture,
        StopFixture::RuntimeLoss | StopFixture::ForeignResume
    ) {
        runtime_loss_fixture(&store, &parent, &candidate.id).await
    } else {
        pause_and_admit_revive(&store, &parent).await
    };
    let revive = store
        .read_admitted_sandbox_operation(&parent.id, shard)
        .await
        .unwrap()
        .unwrap();
    let successor = store
        .publish_original_image_without_followup_fixture(&revive, &reviving)
        .await;
    assert_eq!(successor.status, SandboxStatus::Active);
    assert_ne!(
        successor.runtime.as_ref().unwrap().boot_id,
        parent.runtime.as_ref().unwrap().boot_id
    );
    assert!(
        successor.lifecycle.runtime_generation_high_water
            > parent.lifecycle.runtime_generation_high_water
    );

    if matches!(fixture, StopFixture::LegacyPause | StopFixture::LegacyUnknown) {
        let legacy = store.workspaces.update_one(
            doc! {"_id": candidate.id.as_str()},
            doc! {"$unset": {
                "workspace_initialization_stop_v1": "",
                "workspace_effect_predecessor_pod_v1": "",
            }},
        ).await.unwrap();
        assert_eq!(legacy.modified_count, 1);
    }
    if matches!(fixture, StopFixture::LegacyUnknown) {
        let missing = store.sandboxes.update_one(
            doc! {"_id": successor.id.as_str()},
            doc! {"$unset": {"op_revive_owner_stop_pause_proof": ""}},
        ).await.unwrap();
        assert_eq!(missing.modified_count, 1);
    }

    let fresh = matches!(
        fixture,
        StopFixture::FreshReplacement | StopFixture::RepeatedPod | StopFixture::ChangedParent
    );
    let (replacement, replacement_calls, replacement_reads) = if fresh {
        let clear = store
            .workspaces
            .update_one(
                doc! {"_id": candidate.id.as_str()},
                doc! {"$unset": {"workspace_initialization_stop_v1": ""}},
            )
            .await
            .unwrap();
        assert_eq!(clear.modified_count, 1);
        // Exercise the live provider route without a historical Pause receipt.
        let cleared = store.sandboxes.update_one(
            doc! {"_id": successor.id.as_str()},
            doc! {"$unset": {"op_revive_owner_stop_pause_proof": ""}},
        ).await.unwrap();
        assert_eq!(cleared.modified_count, 1);
        let binding = successor.runtime.as_ref().unwrap();
        let observed = layer3_adapter::RetainedRuntimeReplacement {
            member_uid: captured.member_uid.clone(),
            resource_version: "fixture-provider-version".into(),
            pod_uid: if matches!(fixture, StopFixture::RepeatedPod) {
                captured.pod_uid.clone()
            } else {
                "fixture-replacement-pod".into()
            },
            generation: binding.provision_generation.unwrap(),
            boot_id: binding.boot_id.clone().unwrap(),
            home_identity: captured.home_identity.clone(),
        };
        let (worker, requests, reads) = WorkspaceWorker::initialize_replacement_stop_fixture(
            store.clone(),
            &successor,
            observed,
            &captured.pod_uid,
            matches!(fixture, StopFixture::ChangedParent),
        );
        (worker, requests, Some(reads))
    } else {
        let (worker, requests) =
            WorkspaceWorker::initialize_reply_loss_fixture(store.clone(), &successor);
        (worker, requests, None)
    };
    if matches!(fixture, StopFixture::ForeignReplacement) {
        let home = successor
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap();
        let native = home.receipt.native_authority.as_ref().unwrap();
        let generation = successor
            .runtime
            .as_ref()
            .unwrap()
            .provision_generation
            .unwrap();
        let foreign = doc! {"replacement": {"captured": captured_doc, "observed": {
            "member_uid": &native.sandbox_uid,
            "resource_version": "fixture-provider-version",
            "pod_uid": "fixture-replacement-pod",
            "generation": i64::try_from(generation).unwrap(),
            "boot_id": "d".repeat(32),
            "home_identity": home.identity().unwrap(),
        }}};
        let changed = store
            .workspaces
            .update_one(
                doc! {"_id": candidate.id.as_str()},
                doc! {"$set": {"workspace_initialization_stop_v1.stop.physical": foreign}},
            )
            .await
            .unwrap();
        assert_eq!(changed.modified_count, 1);
    }
    if matches!(fixture, StopFixture::ForeignResume) {
        let changed = store
            .workspaces
            .update_one(
                doc! {"_id": candidate.id.as_str()},
                doc! {"$set": {
                    "workspace_initialization_stop_v1.stop.physical.runtime_loss.resume.operation_id":
                        "foreign-resume-effect",
                }},
            )
            .await
            .unwrap();
        assert_eq!(changed.modified_count, 1);
    }
    if matches!(fixture, StopFixture::ForeignOwner) {
        let changed = store
            .workspaces
            .update_one(
                doc! {"_id": candidate.id.as_str()},
                doc! {"$set": {"workspace_initialization_stop_v1.owner": "another-owner"}},
            )
            .await
            .unwrap();
        assert_eq!(changed.modified_count, 1);
    }
    if matches!(fixture, StopFixture::ForeignPause) {
        let boot = "d".repeat(32);
        let mut other_binding = binding.clone();
        other_binding.boot_id = Some(boot.clone());
        let receipt = pause_receipt_sha256(&other_binding, &captured.home_identity).unwrap();
        let changed = store
            .workspaces
            .update_one(
                doc! {"_id": candidate.id.as_str()},
                doc! {"$set": {
                    "workspace_initialization_stop_v1.stop.physical.pause.runtime.boot_id": &boot,
                    "workspace_initialization_stop_v1.stop.physical.pause.binding.boot_id": boot,
                    "workspace_initialization_stop_v1.stop.physical.pause.terminal.receipt_sha256": receipt,
                }},
            )
            .await
            .unwrap();
        assert_eq!(changed.modified_count, 1);
    }
    store
        .workspaces
        .update_one(
            doc! {"_id": candidate.id.as_str()},
            doc! {
                "$set": {"op_lease.lease_until_ms": 0_i64, "work_lease_expires_at": Bson::Null},
                "$unset": {"record.work.lease": ""},
            },
        )
        .await
        .unwrap();
    if matches!(
        fixture,
        StopFixture::LegacyUnknown | StopFixture::ForeignReplacement
            | StopFixture::ForeignPause
            | StopFixture::ForeignOwner
            | StopFixture::ForeignResume
            | StopFixture::ChangedParent
            | StopFixture::RepeatedPod
    ) {
        assert_eq!(
            replacement.run_one(&candidate.id, SystemTime::now()).await,
            Err(SandboxStoreError::Conflict)
        );
        let current = store.get_workspace(&candidate.id).await.unwrap().unwrap();
        assert_eq!(current.status, WorkspaceStatus::Preparing);
        assert!(replacement_calls.lock().unwrap().is_empty());
        if let Some(reads) = replacement_reads {
            assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 1);
            let parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
            let expected = successor.revision + u64::from(matches!(fixture, StopFixture::ChangedParent));
            assert_eq!(parent.revision, expected);
        }
        let row = store
            .workspaces
            .find_one(doc! {"_id": candidate.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        assert!(!row.contains_key("workspace_initialization_interrupted_v1"));
        let events = store.sandbox_events(&parent.id, 0, 50).await.unwrap();
        assert!(!events.iter().any(|event| matches!(&event.kind,
            SandboxEventKind::WorkspaceFailed { workspace_id, .. } if workspace_id == &candidate.id
        )));
        client.database(&name).drop().await.unwrap();
        return;
    }
    let publish = replacement.run_one(&candidate.id, SystemTime::now());
    let settled = if let Some(unknown) = unknown {
        unknown.publish(publish, &candidate.id).await
    } else {
        publish.await
    };
    assert!(settled.unwrap());
    let failed = store.get_workspace(&candidate.id).await.unwrap().unwrap();
    assert_eq!(failed.status, WorkspaceStatus::Failed);
    let owner = Caller::new(
        failed.owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    assert_eq!(
        store
            .begin_workspace_prepare_recovery(
                &failed.id,
                &owner,
                "retry",
                layer2_core::now_rfc3339()
            )
            .await,
        Err(SandboxStoreError::WorkspaceRecoveryConflict),
        "physical stop does not establish that the retained Home is clear",
    );
    assert_eq!(
        failed.failed.as_ref().unwrap().class,
        "workspace_initialization_interrupted"
    );
    assert!(failed.work.lease.is_none());
    assert!(failed.operation_lease().is_none());
    assert!(failed.resolved_commit.is_none());
    assert!(replacement_calls.lock().unwrap().is_empty());
    if let Some(reads) = replacement_reads {
        assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 1);
    }
    let old_lease: ActiveOpLease =
        mongodb::bson::deserialize_from_document(original_lease.clone()).unwrap();
    assert_eq!(old_lease.originating_fence(), originating_fence);
    assert!(old_lease.op_fence > originating_fence);
    assert_eq!(
        store
            .publish_workspace_initialization(
                &pinned,
                &parent,
                &old_lease,
                pinned.clone(),
                &layer2_core::now_rfc3339(),
            )
            .await,
        Err(SandboxStoreError::Conflict),
    );
    assert!(!replacement
        .run_one(&candidate.id, SystemTime::now())
        .await
        .unwrap());
    let row = store
        .workspaces
        .find_one(doc! {"_id": candidate.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(!row.contains_key("workspace_effect_target"));
    assert!(!row.contains_key("discarded_initialization_lease"));
    let interrupted = row
        .get_document("workspace_initialization_interrupted_v1")
        .unwrap();
    assert!(
        crate::store::work_publication::workspace::displacement::read_interruption(
            &store,
            &failed,
            interrupted,
        )
        .await
        .unwrap()
    );
    let captured = interrupted.get_document("stop").unwrap();
    assert_eq!(
        captured.get_str("workspace").unwrap(),
        candidate.id.as_str()
    );
    assert_eq!(captured.get_document("target").unwrap(), original_target);
    let settlement_lease = interrupted.get_document("lease").unwrap();
    assert_eq!(settlement_lease["op_id"], original_lease["op_id"]);
    assert_ne!(
        settlement_lease["owner_member"],
        original_lease["owner_member"]
    );
    assert!(
        settlement_lease.get_i64("op_fence").unwrap() > original_lease.get_i64("op_fence").unwrap()
    );
    assert_eq!(
        captured.get_i64("originating_fence").unwrap(),
        i64::try_from(originating_fence).unwrap()
    );
    let events = store.sandbox_events(&parent.id, 0, 50).await.unwrap();
    assert_eq!(events.iter().filter(|event| matches!(&event.kind,
        SandboxEventKind::WorkspaceFailed { workspace_id, .. } if workspace_id == &candidate.id
    )).count(), 1);
    assert!(!events.iter().any(|event| matches!(&event.kind,
        SandboxEventKind::WorkspaceReady { workspace_id, .. } if workspace_id == &candidate.id
    )));
    client.database(&name).drop().await.unwrap();
}

#[derive(Default)]
struct DisplacementCommitTrace {
    commits: Vec<Document>,
    operation_times: Vec<mongodb::bson::Timestamp>,
    workspace_reads: Vec<Document>,
}

struct UnknownDisplacementCommit {
    client: Client,
    app: String,
    trace: Arc<std::sync::Mutex<DisplacementCommitTrace>>,
}

impl UnknownDisplacementCommit {
    async fn new(database: &str) -> Self {
        use mongodb::event::{command::CommandEvent, EventHandler};
        let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
        let mut options = mongodb::options::ClientOptions::parse(uri).await.unwrap();
        let app = format!("{database}-lost-displacement-commit");
        options.app_name = Some(app.clone());
        let trace = Arc::new(std::sync::Mutex::new(DisplacementCommitTrace::default()));
        let observed = Arc::clone(&trace);
        options.command_event_handler = Some(EventHandler::callback(move |event| match event {
            CommandEvent::Started(event) if event.command_name == "commitTransaction" => {
                observed.lock().unwrap().commits.push(event.command);
            }
            CommandEvent::Succeeded(event)
                if event.command_name == "commitTransaction"
                    && event.reply.contains_key("writeConcernError") =>
            {
                if let Ok(at) = event.reply.get_timestamp("operationTime") {
                    observed.lock().unwrap().operation_times.push(at);
                }
            }
            CommandEvent::Started(event)
                if event.command.get_str("find").ok() == Some("workspaces") =>
            {
                let mut trace = observed.lock().unwrap();
                if !trace.commits.is_empty() {
                    trace.workspace_reads.push(event.command);
                }
            }
            _ => {}
        }));
        Self {
            client: Client::with_options(options).unwrap(),
            app,
            trace,
        }
    }

    async fn publish(
        self,
        publish: impl std::future::Future<Output = Result<bool, SandboxStoreError>>,
        id: &WorkspaceId,
    ) -> Result<bool, SandboxStoreError> {
        use crate::store::{WorkspacePublicationGate, WORKSPACE_PUBLICATION_GATE};
        use std::time::Duration;

        let admin = self.client.database("admin");
        let gate = Arc::new(WorkspacePublicationGate::default());
        let arm = async {
            tokio::time::timeout(Duration::from_secs(15), gate.entered.notified())
                .await.expect("reconciliation must enter displacement publication");
            *self.trace.lock().unwrap() = DisplacementCommitTrace::default();
            admin.run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"times": 5_i32},
                "data": {
                    "appName": &self.app, "failCommands": ["commitTransaction"],
                    "writeConcernError": {"code": 50_i32, "codeName": "MaxTimeMSExpired",
                        "errmsg": "fixture displacement commit acknowledgement loss"},
                },
            }).await.unwrap();
            gate.released.notify_one();
        };
        let (outcome, ()) = tokio::join!(WORKSPACE_PUBLICATION_GATE.scope(gate.clone(), publish), arm);
        admin.run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await.unwrap();

        let trace = self.trace.lock().unwrap();
        assert_eq!(trace.commits.len(), 5);
        for commit in &trace.commits {
            assert_eq!(commit.get("lsid"), trace.commits[0].get("lsid"));
            assert_eq!(commit.get("txnNumber"), trace.commits[0].get("txnNumber"));
        }
        let [read] = trace.workspace_reads.as_slice() else {
            panic!("expected one scoped displacement readback");
        };
        assert_eq!(
            read.get_document("filter").unwrap(),
            &doc! {"_id": id.as_str(), "status": "failed"},
        );
        let concern = read.get_document("readConcern").unwrap();
        assert_eq!(concern.get_str("level").unwrap(), "majority");
        assert_eq!(
            concern.get_timestamp("afterClusterTime").unwrap(),
            trace
                .operation_times
                .iter()
                .copied()
                .max_by_key(|at| (at.time, at.increment))
                .expect("original displacement commit operation time"),
        );
        outcome
    }
}

async fn pause_and_admit_revive(store: &MongoSandboxStore, parent: &Sandbox) -> Sandbox {
    let mut session = store.client.start_session().await.unwrap();
    let at = layer2_core::now_rfc3339();
    let (session, pausing, _) =
        stage_pause(store, &mut session, parent, "fixture-workspace-pause", &at)
            .await
            .unwrap_or_else(|_| panic!("admit fixture Pause"));
    assert!(matches!(
        commit_transaction(session).await,
        CommitOutcome::Committed
    ));
    let shard = layer2_core::sandbox_shard_id(parent.id.as_str());
    let pause = store
        .read_admitted_sandbox_operation(&parent.id, shard)
        .await
        .unwrap()
        .unwrap();
    let receipt = pause_receipt_sha256(
        pausing.runtime.as_ref().unwrap(),
        &pausing.retained_home_recovery().unwrap().home_identity,
    )
    .unwrap();
    assert_eq!(
        store
            .publish_retained_pause(&pause, &receipt, |current| {
                let mut paused = current.clone();
                paused.lifecycle.suspended_runtime = paused.runtime.take().map(Box::new);
                paused
                    .transition(SandboxStatus::Paused, at.clone(), None)
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                Ok(paused)
            })
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    let paused = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    store
        .admit_provided_credential_revive_fixture(&paused, &layer2_core::now_rfc3339())
        .await
}

async fn runtime_loss_fixture(
    store: &Arc<MongoSandboxStore>,
    parent: &Sandbox,
    workspace_id: &WorkspaceId,
) -> Sandbox {
    use layer2_core::sandbox::store::{
        SandboxReconciliationStore, SandboxRuntimeLossOutcome, SandboxRuntimeLossRequest,
    };
    use layer3_adapter::{
        RetainedStartupPolicyPredecessor, RuntimeHandle, RuntimeTransitionAction,
        RuntimeTransitionPermit,
    };

    // A second real pinned initialization must agree with the first. The
    // complete scan cannot qualify Resume from a single good row.
    let mut second = workspace(parent, "wks_second_pinned_workspace_runtime", "second");
    second.profile.digest = layer2_core::profiles::content_digest(&second.profile.content).unwrap();
    second.work.execution = Some(Default::default());
    let mut admission = workspace_admission(second.clone());
    admission.event_at = layer2_core::now_rfc3339();
    store.admit_workspace(admission).await.unwrap();
    let parent_snapshot = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let parent = &parent_snapshot;
    let (second_worker, calls) =
        WorkspaceWorker::initialize_reply_loss_fixture(store.clone(), parent);
    assert!(second_worker
        .run_one(&second.id, SystemTime::now())
        .await
        .unwrap());
    assert_eq!(calls.lock().unwrap().len(), 1);
    let second_filter = doc! {"_id": second.id.as_str()};
    let second_row = store
        .workspaces
        .find_one(second_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let original_capture = second_row
        .get_document("workspace_effect_predecessor_pod_v1")
        .unwrap()
        .clone();
    let removed = store
        .workspaces
        .update_one(
            second_filter.clone(),
            doc! {"$unset": {"workspace_effect_predecessor_pod_v1": ""}},
        )
        .await
        .unwrap();
    assert_eq!(removed.modified_count, 1);

    // This Runtime was serving under an installed receiver owner before its loss.
    let installed = store
        .sandboxes
        .update_one(
            doc! {"_id": parent.id.as_str(), "owner_epoch": Bson::Null},
            doc! {"$set": {"owner_epoch": 1_i64}},
        )
        .await
        .unwrap();
    assert_eq!(installed.modified_count, 1);
    assert_eq!(
        store
            .recover_runtime_loss(SandboxRuntimeLossRequest {
                sandbox_id: parent.id.clone(),
                expected_revision: parent.revision,
                expected_lease: parent.operation_lease().cloned(),
                expected_runtime: parent.runtime.clone(),
                native_retirement_finality: false,
                retain_runtime: true,
                interruption_cause: Default::default(),
                observed_at: layer2_core::now_rfc3339(),
            })
            .await
            .unwrap(),
        SandboxRuntimeLossOutcome::RecoveryScheduled
    );
    let shard = layer2_core::sandbox_shard_id(parent.id.as_str());
    let admitted = store
        .read_admitted_sandbox_operation(&parent.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(admitted.lease.owner_member, "unclaimed");
    assert_eq!(admitted.owner_epoch, 1);
    let Confirmed::Applied(ctx) = store
        .sandbox_phases(SandboxStatus::Reviving.as_str())
        .claim_unclaimed_operation(&admitted, "fixture-runtime-loss", admitted.owner_epoch + 1)
        .await
        .unwrap()
    else {
        panic!("the recovery worker did not acquire the admitted Revive");
    };
    assert_eq!(ctx.owner_epoch, 2);
    assert_eq!(ctx.lease.op_id, admitted.lease.op_id);
    let reviving = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let source = parent.runtime.as_ref().unwrap();
    let home = parent
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    let authority = home.receipt.native_authority.as_ref().unwrap();
    let permit = RuntimeTransitionPermit {
        runtime: RuntimeHandle::new(&source.runtime_id),
        generation: source.provision_generation.unwrap(),
        controller_uid: authority.sandbox_uid.clone(),
        resource_version: "fixture-provider-version".into(),
        operation_id: ctx
            .keys()
            .supervisor_operation_key("revive.resume")
            .to_string(),
        action: RuntimeTransitionAction::Resume,
    };
    let assert_waits = || async {
        assert!(matches!(
            store
                .retained_transition_permit(&ctx, &reviving, Some(&permit))
                .await,
            Err(SandboxStoreError::Unavailable(_)),
        ));
    };
    assert_waits().await;
    let stored_permit = mongodb::bson::serialize_to_document(&permit).unwrap();
    let filter = doc! {"_id": reviving.id.as_str()};
    // Simulate a permit reserved by a Manager that predates Workspace stop recording.
    store
        .sandboxes
        .update_one(
            filter.clone(),
            doc! {"$set": {"op_runtime_transition_permit": stored_permit}},
        )
        .await
        .unwrap();
    assert!(matches!(
        store
            .retained_transition_permit(&ctx, &reviving, None)
            .await,
        Err(SandboxStoreError::Unavailable(_))
    ));
    assert_waits().await;
    assert!(matches!(
        store.read_revive_resume_replay(&ctx).await,
        Err(SandboxStoreError::Unavailable(_))
    ));
    store
        .sandboxes
        .update_one(
            filter,
            doc! {"$unset": {"op_runtime_transition_permit": ""}},
        )
        .await
        .unwrap();
    let damaged_stop = store
        .workspaces
        .update_one(
            doc! {"_id": workspace_id.as_str()},
            doc! {"$set": {"workspace_initialization_stop_v1": Bson::Null}},
        )
        .await
        .unwrap();
    assert_eq!(damaged_stop.modified_count, 1);
    assert_waits().await;
    let stopped = RetainedStartupPolicyPredecessor {
        uid: authority.sandbox_uid.clone(),
        resource_version: permit.resource_version.clone(),
        request_sha256: "a".repeat(64),
        home_identity: home.identity().unwrap(),
        image: source.runtime_version.clone(),
        generation: source.provision_generation.unwrap(),
        journal_recovery: false,
    };
    assert!(matches!(
        store.observe_workspace_predecessor_pod(&reviving).await,
        Err(SandboxStoreError::Unavailable(_))
    ));
    let restored = store
        .workspaces
        .update_one(
            second_filter.clone(),
            doc! {"$set": {"workspace_effect_predecessor_pod_v1": original_capture.clone()}},
        )
        .await
        .unwrap();
    assert_eq!(restored.modified_count, 1);
    let changed = store
        .workspaces
        .update_one(
            second_filter.clone(),
            doc! {"$set": {"workspace_effect_predecessor_pod_v1.pod.pod_uid": "different-pod"}},
        )
        .await
        .unwrap();
    assert_eq!(changed.modified_count, 1);
    assert_eq!(
        store.observe_workspace_predecessor_pod(&reviving).await,
        Err(SandboxStoreError::Conflict)
    );
    let restored = store
        .workspaces
        .update_one(
            second_filter.clone(),
            doc! {"$set": {"workspace_effect_predecessor_pod_v1": original_capture}},
        )
        .await
        .unwrap();
    assert_eq!(restored.modified_count, 1);
    let captured = store
        .observe_workspace_predecessor_pod(&reviving)
        .await
        .unwrap()
        .unwrap();
    let member = "workspace_effect_predecessor_pod_v1.pod.member_uid";
    let foreign = store
        .workspaces
        .update_one(
            doc! {"_id": workspace_id.as_str()},
            doc! {"$set": {(member): "foreign-provider-member"}},
        )
        .await
        .unwrap();
    assert_eq!(foreign.modified_count, 1);
    assert_eq!(
        store.observe_workspace_predecessor_pod(&reviving).await,
        Err(SandboxStoreError::Conflict),
    );
    let restored = store
        .workspaces
        .update_one(
            doc! {"_id": workspace_id.as_str()},
            doc! {"$set": {(member): &captured.member_uid}},
        )
        .await
        .unwrap();
    assert_eq!(restored.modified_count, 1);
    assert_eq!(
        store
            .retained_runtime_loss_resume_permit(&ctx, &reviving, &permit, &stopped, &captured)
            .await
            .unwrap(),
        Confirmed::Applied(Some(permit.clone()))
    );
    assert_eq!(
        store
            .retained_transition_permit(&ctx, &reviving, None)
            .await
            .unwrap(),
        Confirmed::Replayed(Some(permit.clone()))
    );
    // A replay must also read all rows after the reservation has committed.
    let second_row = store
        .workspaces
        .find_one(second_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let qualified_stop = second_row
        .get_document("workspace_initialization_stop_v1")
        .unwrap()
        .clone();
    let changed = store
        .workspaces
        .update_one(
            second_filter.clone(),
            doc! {"$unset": {"workspace_initialization_stop_v1": ""}},
        )
        .await
        .unwrap();
    assert_eq!(changed.modified_count, 1);
    assert!(matches!(
        store.read_revive_resume_replay(&ctx).await,
        Err(SandboxStoreError::Unavailable(_))
    ));
    let restored = store
        .workspaces
        .update_one(
            second_filter,
            doc! {"$set": {"workspace_initialization_stop_v1": qualified_stop}},
        )
        .await
        .unwrap();
    assert_eq!(restored.modified_count, 1);
    assert_eq!(
        store.read_revive_resume_replay(&ctx).await.unwrap(),
        Some(permit)
    );
    let row = store
        .workspaces
        .find_one(doc! {"_id": workspace_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let evidence = row
        .get_document("workspace_initialization_stop_v1")
        .unwrap();
    assert_eq!(
        evidence.get_document("target").unwrap(),
        row.get_document("workspace_effect_target").unwrap()
    );
    reviving
}
