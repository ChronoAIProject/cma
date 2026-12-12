#[path = "sandbox_control_deadline_tests/settlement_tests.rs"]
mod settlement_tests;

use super::*;
use layer2_core::sandbox::{SandboxLifecycleResult, SandboxLifecycleResultState};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn queued_pause_deadline_survives_application_and_store_restart() {
    check_queued_deadline(SandboxControl::Pause).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn queued_revive_deadline_survives_application_and_store_restart() {
    check_queued_deadline(SandboxControl::Revive).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn queued_retirement_deadline_survives_application_and_store_restart() {
    check_queued_deadline(SandboxControl::Retire).await;
}

async fn check_queued_deadline(command: SandboxControl) {
    use layer2_core::sandbox::store::SandboxEventStore;
    use layer2_core::sandbox_usage_service::SandboxUsageStore;
    let (client, name) = database("sandbox_controls_deadline").await;
    let store = retained::open(&client, &name).await;
    let (service, worker) = retained::controls(&store);
    let parent = match command {
        SandboxControl::Revive => {
            store
                .seed_retained_paused_sandbox("sbx_control_revive")
                .await
        }
        _ => {
            let (parent, agents) = crate::store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests::active_pause_fixture(&store, "deadline").await;
            if command == SandboxControl::Pause {
                let mut workspace =
                    ready_workspace(&parent, agents[0].workspace_id.as_str(), "project");
                for agent in agents {
                    let mut admission =
                        agent_admission(&workspace, &agent.creation_key, agent.id.as_str());
                    admission.agent_id = agent.id;
                    admission.worktree_id = agent.worktree_id;
                    let mut tree = admission.materialize(&workspace).unwrap().worktree;
                    tree.status = WorktreeStatus::Ready;
                    store.create_worktree(tree).await.unwrap();
                    workspace.next_worktree_number += 1;
                }
                store.create_workspace(workspace).await.unwrap();
            }
            parent
        }
    };
    let owner = context("owner");
    let mut record = service
        .admit(
            &owner,
            "fixture",
            SandboxControlSubmission {
                sandbox_id: parent.id.clone(),
                command,
                expected_revision: parent.revision,
                idempotency_key: "deadline".into(),
            },
        )
        .await
        .unwrap();
    let now = SystemTime::now();
    record.admitted_at = layer2_core::rfc3339_at(now - Duration::from_secs(100));
    record.queue_deadline = layer2_core::rfc3339_at(now + Duration::from_secs(200));
    record.validate().unwrap();
    // Simulate a retained queued receipt without waiting on a wall-clock timer.
    store.sandbox_controls.update_one(doc! {"_id":record.envelope.command_id.as_str()}, doc! {"$set": {
            "record.admitted_at": &record.admitted_at, "record.queue_deadline": &record.queue_deadline, "queue_deadline": &record.queue_deadline,
        }}).await.unwrap();
    // Prior operation completion is logged while the control is queued.
    // Admission precedes this event; application must not backdate the next.
    store
        .append_sandbox_event(
            &parent.id,
            layer2_core::rfc3339_at(now - Duration::from_secs(50)),
            layer2_core::sandbox::SandboxEventKind::StatusChanged {
                from: SandboxStatus::Reviving,
                to: SandboxStatus::Active,
            },
        )
        .await
        .unwrap();
    let replica = retained::open(&client, &name).await;
    let retained = replica
        .sandbox_control(&record.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained, record);
    let before = SandboxLifecycleResult::queued_control(&retained, now).unwrap();
    worker.run_one(&retained.envelope.command_id).await.unwrap();
    let applied = service
        .read(&owner, "fixture", &retained.envelope.command_id)
        .await
        .unwrap();
    let root = replica.get_sandbox(&parent.id).await.unwrap().unwrap();
    let SandboxControlStatus::Applied { at: applied_at, .. } = applied.status.clone() else {
        panic!("queued {command:?} was not applied: {:?}", applied.status);
    };
    assert!(applied_at > record.admitted_at);
    assert_eq!(root.updated_at, applied_at);
    assert_eq!(root.work.ready_at, applied_at);
    let lease = root
        .in_flight_operation()
        .expect("scheduled command must own a real successor lease");
    // Execution custody and the operation deadline start at acquisition.
    // Only the caller's ninety-second observation budget starts in the queue.
    let acquired_ms = lease.lease_until_ms
        - i64::try_from(layer2_core::sandbox::lifecycle::ActiveOpLease::LEASE_DURATION.as_millis())
            .unwrap();
    let applied_ms =
        i64::try_from(layer2_core::seconds_from_rfc3339(&applied_at).unwrap()).unwrap() * 1000;
    assert!(
        acquired_ms >= applied_ms,
        "queued work must acquire fresh custody"
    );
    assert_eq!(
        lease.deadline_at_ms,
        acquired_ms + i64::try_from(lease.op_kind.hard_deadline().as_millis()).unwrap()
    );
    assert_eq!(
        lease.op_id,
        retained.envelope.command_id.as_str(),
        "the successor must carry the admitted command identity"
    );
    let events = replica.sandbox_events(&root.id, 0, 100).await.unwrap();
    assert!(events
        .windows(2)
        .all(|pair| pair[0].appended_at <= pair[1].appended_at));
    let event = events.last().unwrap();
    assert_eq!(event.appended_at, applied_at);
    assert!(matches!(
        event.kind,
        layer2_core::sandbox::SandboxEventKind::StatusChanged { .. }
    ));
    let usage = replica.usage(&root.id).await.unwrap().unwrap();
    let applied_seconds = layer2_core::seconds_from_rfc3339(&applied_at).unwrap();
    assert_eq!(usage.last_observed_at, applied_seconds);
    let intervals = replica
        .usage_events(&root.id, &PageRequest::new(100, None).unwrap())
        .await
        .unwrap();
    assert_eq!(intervals.items.last().unwrap().ended_at, applied_seconds);
    assert!(intervals
        .items
        .iter()
        .all(|interval| interval.ended_at >= interval.started_at));
    let public = layer2_core::sandbox::SandboxService::new(
        replica.clone(),
        Arc::new(layer2_core::profiles::InMemoryProfileStore::default()),
        layer2_core::sandbox::SandboxPolicy::default(),
        Arc::new(layer2_core::sandbox::FixedSandboxCredentialPrerequisite::Ready),
    );
    let result = public
        .lifecycle_result(&owner.caller, &root)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.operation_id, before.operation_id);
    assert_eq!(result.started_at, before.started_at);
    assert_eq!(result.result_due_at, before.result_due_at);
    assert_eq!(
        result.state,
        SandboxLifecycleResultState::RecoverablePending
    );
    assert_eq!(
        replica
            .sandbox_control(&retained.envelope.command_id)
            .await
            .unwrap(),
        Some(applied.clone())
    );
    // Older applications used a direct-owner operation ID. A receipt for
    // the same Sandbox and second must never backdate a different operation.
    let transitions = events
        .iter()
        .rev()
        .filter(|event| layer2_core::sandbox::SandboxLifecycleAdmission::is_boundary(event))
        .cloned()
        .collect::<Vec<_>>();
    let mut old = applied.clone();
    old.envelope.command_id = layer2_core::ids::SandboxCommandId::generate();
    assert!(
        layer2_core::sandbox::SandboxLifecycleAdmission::from_history(&root, &transitions, &[old])
            .is_none()
    );
    assert!(
        layer2_core::sandbox::SandboxLifecycleAdmission::from_history(
            &root,
            &transitions,
            &[applied.clone(), applied.clone()]
        )
        .is_none()
    );
    let no_evidence = SandboxLifecycleResult::observe(&root, None, now, true).unwrap();
    assert_eq!(
        no_evidence.started_at,
        Some(layer2_core::rfc3339_at(
            SystemTime::UNIX_EPOCH + Duration::from_millis(u64::try_from(acquired_ms).unwrap())
        ))
    );
    if command != SandboxControl::Retire {
        let failed = check_owner_join(&client, &name, &root, command, &before).await;
        let fresh = retained::open(&client, &name).await;
        let failed_result = layer2_core::sandbox::SandboxService::new(
            fresh.clone(),
            Arc::new(layer2_core::profiles::InMemoryProfileStore::default()),
            layer2_core::sandbox::SandboxPolicy::default(),
            Arc::new(layer2_core::sandbox::FixedSandboxCredentialPrerequisite::Ready),
        )
        .lifecycle_result(&owner.caller, &failed)
        .await
        .unwrap()
        .unwrap();
        assert_eq!(failed_result.state, SandboxLifecycleResultState::Failed);
        assert_eq!(failed_result.operation_id, result.operation_id);
        assert_eq!(failed_result.started_at, before.started_at);
        assert_eq!(failed_result.result_due_at, before.result_due_at);
        let transitions = fresh
            .sandbox_events(&failed.id, 0, 100)
            .await
            .unwrap()
            .into_iter()
            .rev()
            .filter(layer2_core::sandbox::SandboxLifecycleAdmission::is_boundary)
            .collect::<Vec<_>>();
        assert!(
            layer2_core::sandbox::SandboxLifecycleAdmission::from_history(
                &failed,
                &transitions,
                &[applied.clone(), applied.clone()],
            )
            .is_none(),
            "ambiguous receipts must not invent a deadline"
        );
    }
    client.database(&name).drop().await.unwrap();
}

async fn check_owner_join(
    client: &Client,
    database: &str,
    sandbox: &Sandbox,
    command: SandboxControl,
    queued: &SandboxLifecycleResult,
) -> Sandbox {
    use crate::store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests::failed_result_tests::{
        fail, keyed_call, router_with_operations,
    };
    use axum::http::{Method, StatusCode};
    let path = format!("/api/v1/sandboxes/{}", sandbox.id);
    let action = match command {
        SandboxControl::Pause => "pause",
        SandboxControl::Revive => "revive",
        SandboxControl::Retire => unreachable!(),
    };
    let post = format!("{path}/{action}");
    let open = || async {
        router_with_operations(
            retained::open(client, database).await,
            Arc::new(
                crate::store::MongoOperationStore::open_for_test(client, database)
                    .await
                    .unwrap(),
            ),
        )
    };
    let owner = sandbox.owner.as_str();
    let send = |app, key| keyed_call(app, &post, Method::POST, owner, key, StatusCode::ACCEPTED);
    let app = open().await;
    let first = send(&app, "first").await;
    let joined = send(&app, "fresh").await;
    let reopened = open().await;
    let detail = keyed_call(&reopened, &path, Method::GET, owner, "read", StatusCode::OK).await;
    let expected = serde_json::to_value(queued).unwrap();
    for body in [&first, &joined, &detail] {
        let result = &body["lifecycle"]["result"];
        for field in ["operation_id", "started_at", "result_due_at", "state"] {
            assert_eq!(result[field], expected[field], "owner {action} {field}");
        }
        assert_eq!(result, &detail["lifecycle"]["result"]);
    }
    let store = retained::open(client, database).await;
    assert_eq!(
        store.get_sandbox(&sandbox.id).await.unwrap().as_ref(),
        Some(sandbox)
    );
    let failed = fail(
        &store,
        &sandbox.id,
        &layer2_core::rfc3339_at(SystemTime::now() + Duration::from_secs(1)),
    )
    .await;
    let replay = send(&reopened, "first").await;
    assert_eq!(
        first, replay,
        "after failure a reopened same-key POST must replay the stored 202"
    );
    failed
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn queued_owner_control_blocks_inactivity_until_its_receipt_is_settled() {
    use layer2_core::sandbox::store::{
        SandboxInactivityPauseRequest, SandboxMaintenanceOutcome, SandboxMaintenanceStore,
    };
    let (client, name) = database("sandbox_controls_inactivity").await;
    let f = Fixture::new(&client, &name).await;
    let request = SandboxInactivityPauseRequest {
        sandbox_id: f.parent.id.clone(),
        requested_at: layer2_core::now_rfc3339(),
        pause_after_seconds: 900,
        auto_pause_enabled: false,
        expected_policy_revision: None,
        cause: Default::default(),
    };
    assert_eq!(
        f.store
            .preview_inactivity_pause(request.clone())
            .await
            .unwrap(),
        SandboxMaintenanceOutcome::Scheduled
    );
    let record = f.admit("pending-owner-control").await.unwrap();
    assert_eq!(
        f.store
            .schedule_inactivity_pause(request.clone())
            .await
            .unwrap(),
        SandboxMaintenanceOutcome::NotEligible
    );
    f.store
        .reject_sandbox_control(&record, SandboxControlFailure::AuthorityRevoked)
        .await
        .unwrap();
    assert_eq!(
        f.store.schedule_inactivity_pause(request).await.unwrap(),
        SandboxMaintenanceOutcome::Scheduled
    );
    client.database(&name).drop().await.unwrap();
}
