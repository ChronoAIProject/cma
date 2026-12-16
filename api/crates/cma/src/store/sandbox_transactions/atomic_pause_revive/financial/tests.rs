use super::*;
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use crate::store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests::active_pause_fixture;
use layer2_core::sandbox::{
    financial_admission::{
        hold::{HoldIntent, HoldStanding, LifecycleFinancialHold},
        RestrictionReason,
    },
    store::{SandboxEventStore, SandboxLifecycleCommandStore, SandboxStore},
};
use mongodb::bson::{doc, Bson};

use crate::sandbox::worker::fenced_timeout::Confirmed;
use layer3_adapter::{RuntimeHandle, RuntimeTransitionAction, RuntimeTransitionPermit};

#[path = "tests/crash_replay.rs"]
mod crash_replay;

#[path = "tests/lease_race.rs"]
mod lease_race;

fn observation(sandbox: &Sandbox, revision: u64, deadline: u64, restricted: bool) -> HoldIntent {
    HoldIntent::for_observation(
        sandbox,
        &HoldStanding {
            owner: &sandbox.owner,
            account_ref: "sandbox-funding-fixture",
            standing_revision: revision,
            policy_version: "fixture-v1",
            valid_until_ms: deadline,
            restriction: restricted.then_some(RestrictionReason::BufferExceeded),
        },
    )
    .unwrap()
}

fn accept_observation(sandbox: &mut Sandbox, intent: HoldIntent, now: u64) {
    let next = LifecycleFinancialHold::reconcile(sandbox, intent, now).unwrap();
    sandbox.revision += 1;
    sandbox.lifecycle.financial_hold = Some(Box::new(next));
}

#[test]
fn same_revision_renewal_fences_expiry_and_clears_an_availability_hold() {
    let mut sandbox = MongoSandboxStore::retained_pause_fixture_sandbox();
    let first = observation(&sandbox, 8, 10_000, false);
    accept_observation(&mut sandbox, first, 1_000);
    let request = sandbox
        .lifecycle
        .financial_hold
        .as_ref()
        .unwrap()
        .intent()
        .expired_lease(10_000)
        .unwrap();
    let expired = sandbox
        .lifecycle
        .financial_hold
        .as_ref()
        .unwrap()
        .rebase_expiry(&sandbox, &request, 10_000)
        .unwrap();
    assert_eq!(expired.expected_sandbox_revision, sandbox.revision);
    let renewal = observation(&sandbox, 8, 20_000, false);
    let mut renewed = sandbox.clone();
    accept_observation(&mut renewed, renewal, 9_999);
    assert!(renewed
        .lifecycle
        .financial_hold
        .as_ref()
        .unwrap()
        .rebase_expiry(&renewed, &request, 10_000)
        .is_none());
    assert_eq!(
        LifecycleFinancialHold::reconcile(&renewed, expired.clone(), 10_000),
        Err(HoldResult::Superseded)
    );
    accept_observation(&mut sandbox, expired, 10_000);
    assert!(sandbox
        .lifecycle
        .financial_hold
        .as_ref()
        .unwrap()
        .restricted());
    let recover = observation(&sandbox, 8, 20_000, false);
    accept_observation(&mut sandbox, recover, 10_001);
    assert!(!sandbox
        .lifecycle
        .financial_hold
        .as_ref()
        .unwrap()
        .blocks_spending_at(10_001));
}

#[test]
fn reloaded_decision_deduplicates_delivery_and_fences_runtime_and_owner() {
    let mut sandbox = MongoSandboxStore::retained_pause_fixture_sandbox();
    let restricted = observation(&sandbox, 8, 10_000, true);
    accept_observation(&mut sandbox, restricted.clone(), 1_000);
    let encoded = serde_json::to_vec(&sandbox).unwrap();
    let mut reopened: Sandbox = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(
        LifecycleFinancialHold::reconcile(&reopened, restricted.clone(), 2_000),
        Err(HoldResult::AlreadyApplied)
    );
    reopened.runtime.as_mut().unwrap().provision_generation = Some(2);
    assert_eq!(
        LifecycleFinancialHold::reconcile(&reopened, restricted.clone(), 2_000),
        Err(HoldResult::Superseded)
    );
    reopened.runtime.as_mut().unwrap().provision_generation = Some(1);
    reopened.owner = layer2_core::SubjectId::new("owner-after-transfer");
    assert_eq!(
        LifecycleFinancialHold::reconcile(&reopened, restricted, 2_000),
        Err(HoldResult::Superseded)
    );
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn pending_legacy_reuse_supersedes_financial_pause_before_parking() {
    use layer2_core::sandbox::store::AgentStore;

    let (client, name, store) = database().await;
    store.install_sandbox_admission_routing_fixture().unwrap();
    let (active, before) = active_pause_fixture(&store, "finance_reuse_pending").await;
    let pending = client
        .database(&name)
        .collection::<Document>("bridge_allocations");
    pending
        .insert_one(doc! {
            "_id": "fixture-pending-reuse",
            "record": {"placement": {"target": {"sandbox_id": active.id.as_str()}}},
            "channel_reuse": {"phase": "preparing"},
        })
        .await
        .unwrap();
    let restriction = observation(&active, 1, 10_000, true);
    let held = store
        .apply_financial_hold(restriction.clone(), 1_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store.reconcile_financial_lifecycle(&held).await,
        HoldResult::Superseded
    );
    assert_eq!(store.get_sandbox(&active.id).await.unwrap().unwrap(), held);
    for agent in before {
        assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), agent);
    }
    pending
        .update_one(
            doc! {"_id": "fixture-pending-reuse"},
            doc! {"$set": {"channel_reuse.phase": "ready"}},
        )
        .await
        .unwrap();
    assert_eq!(
        store.reconcile_financial_lifecycle(&held).await,
        HoldResult::Accepted {
            operation_id: restriction.delivery_key().unwrap().to_string()
        },
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn top_up_fences_a_queued_financial_pause() {
    let (client, name, store) = database().await;
    store.install_sandbox_admission_routing_fixture().unwrap();
    let (active, _) = active_pause_fixture(&store, "finance_clear_queue").await;
    let held = store
        .apply_financial_hold(observation(&active, 1, 10_000, true), 1_000)
        .await
        .unwrap()
        .unwrap();
    let cleared = store
        .apply_financial_hold(observation(&held, 2, 20_000, false), 2_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store.reconcile_financial_lifecycle(&held).await,
        HoldResult::Superseded
    );
    assert_eq!(
        store.reconcile_financial_lifecycle(&cleared).await,
        HoldResult::AlreadyApplied
    );
    let current = store.get_sandbox(&active.id).await.unwrap().unwrap();
    assert_eq!(current, cleared);
    assert_eq!(current.status, SandboxStatus::Active);
    assert_eq!(current.lifecycle.home, active.lifecycle.home);
    assert!(current.in_flight_operation().is_none());
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn top_up_cancels_only_the_uncommitted_financial_pause() {
    let (client, name, store) = database().await;
    store.install_sandbox_admission_routing_fixture().unwrap();
    for (label, financial, committed) in [
        ("uncommitted", true, false),
        ("committed", true, true),
        ("manual", false, false),
    ] {
        let (active, _) = active_pause_fixture(&store, label).await;
        let held = store
            .apply_financial_hold(observation(&active, 1, 10_000, true), 1_000)
            .await
            .unwrap()
            .unwrap();
        if financial {
            assert!(matches!(
                store.reconcile_financial_lifecycle(&held).await,
                HoldResult::Accepted { .. }
            ));
        } else {
            let manual = SandboxLifecycleCommand::pause(
                held.id.clone(),
                held.owner.clone(),
                layer2_core::now_rfc3339(),
                None,
            );
            assert!(matches!(
                store.schedule_sandbox_lifecycle(manual).await.unwrap(),
                SandboxLifecycleCommandResult::Accepted(_)
            ));
        }
        let pausing = store.get_sandbox(&held.id).await.unwrap().unwrap();
        let operation = pausing.in_flight_operation().unwrap().op_id.clone();
        if committed {
            // The permit's presence is the durable point after which Suspend
            // is entitled to finish, even if the provider reply was lost.
            store
                .sandboxes
                .update_one(
                    doc! {"_id": pausing.id.as_str()},
                    doc! {"$set": {"op_runtime_transition_permit": Bson::Null}},
                )
                .await
                .unwrap();
        }
        let cleared = store
            .apply_financial_hold(observation(&pausing, 2, 20_000, false), 2_000)
            .await
            .unwrap()
            .unwrap();
        let result = store.reconcile_financial_lifecycle(&cleared).await;
        let current = store.get_sandbox(&active.id).await.unwrap().unwrap();
        let lease = current.in_flight_operation().unwrap();
        assert_eq!(lease.op_id, operation);
        assert_eq!(current.lifecycle.home, active.lifecycle.home);
        if financial && !committed {
            assert_eq!(
                result,
                HoldResult::Accepted {
                    operation_id: operation
                }
            );
            assert_eq!(
                lease.phase,
                layer2_core::sandbox::lifecycle::OpExecPhase::FencingRollback
            );
        } else {
            assert_eq!(result, HoldResult::AlreadyApplied);
            assert_eq!(
                lease.phase,
                layer2_core::sandbox::lifecycle::OpExecPhase::Executing
            );
        }
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn committed_financial_pause_keeps_home_and_allows_only_manual_resume_after_top_up() {
    let (client, name, store) = database().await;
    store.install_sandbox_admission_routing_fixture().unwrap();
    let (active, _) = active_pause_fixture(&store, "finance_manual_resume").await;
    let held = store
        .apply_financial_hold(observation(&active, 1, 10_000, true), 1_000)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        store.reconcile_financial_lifecycle(&held).await,
        HoldResult::Accepted { .. }
    ));
    let pausing = store.get_sandbox(&active.id).await.unwrap().unwrap();
    let ctx = store
        .read_admitted_sandbox_operation(
            &pausing.id,
            layer2_core::sandbox_shard_id(pausing.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    let runtime = pausing.runtime.as_ref().unwrap();
    let home = pausing.lifecycle.home.as_ref().unwrap();
    let permit = RuntimeTransitionPermit {
        runtime: RuntimeHandle(runtime.runtime_id.clone()),
        generation: runtime.provision_generation.unwrap(),
        controller_uid: home
            .receipt
            .as_ref()
            .unwrap()
            .native_authority
            .as_ref()
            .unwrap()
            .sandbox_uid
            .clone(),
        resource_version: "fixture-pvc-resource-version".into(),
        operation_id: ctx
            .keys()
            .supervisor_operation_key("pause.suspend")
            .to_string(),
        action: RuntimeTransitionAction::Suspend,
    };
    assert_eq!(
        store
            .retained_transition_permit(&ctx, &pausing, Some(&permit))
            .await
            .unwrap(),
        Confirmed::Applied(Some(permit)),
    );
    let cleared = store
        .apply_financial_hold(observation(&pausing, 2, 20_000, false), 2_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store.reconcile_financial_lifecycle(&cleared).await,
        HoldResult::AlreadyApplied
    );
    let receipt = crate::store::agent_receiver_pause::pause_receipt_sha256(
        runtime,
        &pausing.retained_home_recovery().unwrap().home_identity,
    )
    .unwrap();
    assert_eq!(
        store
            .publish_retained_pause(&ctx, &receipt, |current| {
                let mut next = current.clone();
                next.complete_lifecycle_runtime_suspension(
                    &ctx.lease.owner_member,
                    ctx.lease.op_fence,
                    layer2_core::now_rfc3339(),
                )
                .unwrap();
                Ok(next)
            })
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    let paused = store.get_sandbox(&active.id).await.unwrap().unwrap();
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert!(paused.runtime.is_none());
    assert_eq!(paused.lifecycle.home, active.lifecycle.home);
    let revive = |cause| {
        SandboxLifecycleCommand::revive(
            paused.id.clone(),
            paused.owner.clone(),
            layer2_core::now_rfc3339(),
            cause,
        )
    };
    assert!(matches!(
        store
            .schedule_sandbox_lifecycle(revive(SandboxReviveCause::AgentMessage))
            .await
            .unwrap(),
        SandboxLifecycleCommandResult::NotEligible(_)
    ));
    let SandboxLifecycleCommandResult::Accepted(resumed) = store
        .schedule_sandbox_lifecycle(revive(SandboxReviveCause::ExplicitRequest))
        .await
        .unwrap()
    else {
        panic!("manual Resume was refused")
    };
    assert_eq!(resumed.sandbox.status, SandboxStatus::Reviving);
    assert_eq!(resumed.sandbox.lifecycle.home, active.lifecycle.home);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn clearing_finance_preserves_erasure_and_quarantine_authority() {
    let (client, name, store) = database().await;
    for (name, field) in [
        (
            "erasure",
            crate::store::account_erasure::sandbox_claims::FIELD,
        ),
        ("quarantine", crate::store::sandbox_quarantine::FIELD),
    ] {
        let (active, _) = active_pause_fixture(&store, name).await;
        let held = store
            .apply_financial_hold(observation(&active, 1, 10_000, true), 1_000)
            .await
            .unwrap()
            .unwrap();
        let filter = doc! {"_id": held.id.as_str()};
        store
            .sandboxes
            .update_one(filter.clone(), doc! {"$set": {(field): true}})
            .await
            .unwrap();
        let marked = store
            .sandboxes
            .find_one(filter.clone())
            .await
            .unwrap()
            .unwrap();
        assert!(store
            .apply_financial_hold(observation(&held, 2, 20_000, false), 2_000)
            .await
            .is_err());
        assert_eq!(
            store.sandboxes.find_one(filter).await.unwrap().unwrap(),
            marked
        );
    }
    client.database(&name).drop().await.unwrap();
}
