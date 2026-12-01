//! Operator control is shared across stores, independent of spend metering.
use super::*;
use layer2_core::admission::{AdmissionCause, AdmissionControlStore};
use layer2_core::budget::PlatformSpendLedger;

async fn stop(client: &Client, name: &str) {
    crate::store::admission_control::MongoAdmissionControlStore::open(client, name)
        .await
        .unwrap()
        .change(
            0,
            &SubjectId::new("operator"),
            "contain new admission",
            true,
            100,
        )
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_second_store_refuses_every_fresh_resource_and_message_with_metering_off() {
    let (client, name) = database("operator_fresh").await;
    let (store, agent, parent) = fixture(&name, &client).await;
    let ready = ready_workspace(&parent, "wks_operator_ready", "project");
    store.create_workspace(ready.clone()).await.unwrap();
    let accepted = request(&agent, &parent, "accepted");
    let receipt = store.reserve_command(accepted.clone()).await.unwrap();
    let second = MongoSandboxStore::open(&client, &name).await.unwrap();
    stop(&client, &name).await;
    assert!(!second.admission_state(100).await.unwrap().configured);
    assert!(second
        .admission_state(100)
        .await
        .unwrap()
        .closed_for_registration());
    let paused = SandboxStoreError::AdmissionPaused;
    assert_eq!(
        second
            .admit_sandbox(admission("sbx_operator_fresh", 8))
            .await
            .unwrap_err(),
        paused
    );
    assert_eq!(
        second
            .admit_workspace(workspace_admission(workspace(
                &parent,
                "wks_operator_fresh",
                "new"
            )))
            .await
            .unwrap_err(),
        paused
    );
    assert_eq!(
        second
            .admit_agent(agent_admission(
                &ready,
                "operator_fresh",
                "agt_operator_fresh"
            ))
            .await
            .unwrap_err(),
        paused
    );
    assert_eq!(
        second
            .reserve_command(request(&agent, &parent, "refused"))
            .await
            .unwrap_err(),
        CommandLedgerError::AdmissionPaused
    );
    assert_eq!(
        record(second.reserve_command(accepted).await.unwrap()),
        record(receipt)
    );
    assert_eq!(
        second.model_budget.count_documents(doc! {}).await.unwrap(),
        0
    );
    assert_eq!(
        second
            .agent_commands
            .count_documents(doc! {})
            .await
            .unwrap(),
        1
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn continuation_sandbox_fences_once_while_replay_and_child_steps_preserve_settings_and_audit()
{
    let (client, name) = database("operator_continuation").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut parent = active_sandbox("sbx_operator_children");
    parent.profile.digest = layer2_core::profiles::content_digest(&parent.profile.content).unwrap();
    store.create_sandbox(parent.clone()).await.unwrap();
    let mut ready = ready_workspace(&parent, "wks_operator_ready", "project");
    ready.profile.digest = layer2_core::profiles::content_digest(&ready.profile.content).unwrap();
    store.create_workspace(ready.clone()).await.unwrap();
    stop(&client, &name).await;
    let (mut expected_settings, expected_audit) = policy_snapshot(&client, &name).await;
    assert_eq!(
        expected_settings.len(),
        2,
        "platform and operator stop history"
    );
    assert_eq!(expected_audit.len(), 1, "operator stop audit");
    let platform = expected_settings
        .iter_mut()
        .find(|row| row.get_str("_id").ok() == Some("platform"))
        .unwrap();
    assert_eq!(platform.insert("admission_policy_fence", 1_i64), None);
    let mut sandbox = provisioning_sandbox("sbx_operator_continued");
    sandbox.name = "continued".into();
    sandbox.profile.digest =
        layer2_core::profiles::content_digest(&sandbox.profile.content).unwrap();
    sandbox.origin = layer2_core::sandbox::SandboxOrigin::Trigger {
        launch_id: "launch-before-stop".into(),
    };
    let admission = SandboxAdmission::new(
        sandbox,
        SandboxAdmissionName::Allocate("continued".into()),
        8,
        NOW.into(),
    )
    .unwrap();
    assert_eq!(admission.admission_cause(), AdmissionCause::Continuation);
    let first = store.admit_sandbox(admission.clone()).await.unwrap();
    let SandboxAdmissionResult::Created(created) = first else {
        panic!("new continuation expected")
    };
    let after_sandbox = policy_snapshot(&client, &name).await;
    assert_eq!(after_sandbox, (expected_settings, expected_audit));
    assert!(
        matches!(store.admit_sandbox(admission).await.unwrap(), SandboxAdmissionResult::Existing(existing) if existing.id == created.id)
    );
    assert_eq!(policy_snapshot(&client, &name).await, after_sandbox);
    let mut work = workspace_admission(workspace(&parent, "wks_operator_continued", "continued"));
    work.kind = layer2_core::sandbox::store::WorkspaceAdmissionKind::Trigger;
    work.workspace.origin = layer2_core::sandbox::WorkspaceOrigin::Trigger {
        launch_id: "launch-before-stop".into(),
    };
    work.workspace.profile.digest =
        layer2_core::profiles::content_digest(&work.workspace.profile.content).unwrap();
    assert!(store.admit_workspace(work).await.is_ok());
    assert_eq!(policy_snapshot(&client, &name).await, after_sandbox);
    let mut child = agent_admission(&ready, "operator_continued", "agt_operator_continued");
    child.origin = layer2_core::sandbox::AgentOrigin::Trigger {
        trigger_id: "trigger".into(),
        launch_id: "launch-before-stop".into(),
    };
    child.profile.digest = layer2_core::profiles::content_digest(&child.profile.content).unwrap();
    assert!(store.admit_agent(child).await.is_ok());
    assert_eq!(policy_snapshot(&client, &name).await, after_sandbox);
    client.database(&name).drop().await.unwrap();
}

async fn policy_snapshot(client: &Client, name: &str) -> (Vec<Document>, Vec<Document>) {
    let database = client.database(name);
    let settings = database
        .collection::<Document>("platform_settings")
        .find(doc! {})
        .sort(doc! {"_id": 1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    let audit = database
        .collection::<Document>("activity")
        .find(doc! {})
        .sort(doc! {"_id": 1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    (settings, audit)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn stop_races_admissions_but_every_admission_started_after_acknowledgement_is_refused() {
    use crate::store::settings_barrier::test_support::{Pause, Point};
    use std::sync::Arc;

    let (client, name) = database("operator_race").await;
    let first = MongoSandboxStore::open(&client, &name).await.unwrap();
    let SandboxAdmissionResult::Created(accepted) = first
        .admit_sandbox(admission("sbx_before_stop", 16))
        .await
        .unwrap()
    else {
        panic!("expected a new Sandbox before the stop");
    };

    let pause = Arc::new(Pause::default());
    let observed = pause.client().await;
    let second = MongoSandboxStore::open(&observed, &name).await.unwrap();
    // Hold an open snapshot before it can take the shared settings write.
    // A stream of writers can exhaust the operator's bounded retry budget
    // without exercising admission from a snapshot that predates the stop.
    let release = pause.arm(Point::Snapshot);
    let racing =
        tokio::spawn(async move { second.admit_sandbox(admission("sbx_during_stop", 16)).await });
    pause.wait().await;
    stop(&client, &name).await;
    drop(release);

    assert_eq!(
        racing.await.unwrap().unwrap_err(),
        SandboxStoreError::AdmissionPaused
    );
    assert!(pause.attempts() >= 2, "the stale snapshot must be retried");
    assert_eq!(pause.commits(), 0);
    for n in 0..8 {
        assert_eq!(
            first
                .admit_sandbox(admission(&format!("sbx_after_{n}"), 16))
                .await
                .unwrap_err(),
            SandboxStoreError::AdmissionPaused
        );
    }
    assert_eq!(
        first.get_sandbox(&accepted.id).await.unwrap(),
        Some(accepted)
    );
    assert_eq!(first.sandboxes.count_documents(doc! {}).await.unwrap(), 1);
    assert_eq!(
        first.sandbox_events.count_documents(doc! {}).await.unwrap(),
        1
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_budgeted_message_keeps_spend_precedence_and_no_second_reservation() {
    let (client, name) = database("operator_budgeted").await;
    let (store, agent, parent) = fixture(&name, &client).await;
    super::budget_tests::configure_metered(&store, &agent.owner).await;
    stop(&client, &name).await;
    assert_eq!(
        store
            .reserve_command(request(&agent, &parent, "paused-budgeted"))
            .await
            .unwrap_err(),
        CommandLedgerError::AdmissionPaused
    );
    let start = super::budget_tests::open_platform()
        .period_bounds()
        .unwrap()
        .0;
    let closure = layer2_core::budget::Closure {
        reason: layer2_core::budget::ClosureReason::SpendStop,
        since: 100,
        settings_revision: 1,
        committed_at_entry: 0,
    };
    store.model_budget.update_one(doc! {"_id": crate::store::budget::period_key(start)}, doc! {"$push": {"record.closures": mongodb::bson::serialize_to_bson(&closure).unwrap()}}).await.unwrap();
    assert_eq!(
        store
            .reserve_command(request(&agent, &parent, "spent"))
            .await
            .unwrap_err(),
        CommandLedgerError::Budget(layer2_core::budget::BudgetError::PlatformExhausted)
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn operator_stop_does_not_prevent_cancelling_an_already_queued_response() {
    let (client, name) = database("operator_cancel").await;
    let (store, _, _, request, source) =
        super::queued_cancellation_tests::queued(&name, &client).await;
    stop(&client, &name).await;
    let QueuedCancellationOutcome::Applied(cancelled) =
        store.cancel_queued_response(request.clone()).await.unwrap()
    else {
        panic!("queued cancellation expected")
    };
    assert_eq!(cancelled.response.status, AgentResponseStatus::Cancelled);
    assert_eq!(cancelled.response.receipt, source.receipt);
    assert!(
        matches!(store.cancel_queued_response(request).await.unwrap(), QueuedCancellationOutcome::Applied(replay) if replay == cancelled)
    );
    client.database(&name).drop().await.unwrap();
}
