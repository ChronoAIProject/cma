use super::*;
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use layer2_core::sandbox::store::{AgentStore, SandboxStore};
use layer2_core::sandbox::*;
const NOW: &str = "2026-09-05T00:30:00Z";
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use layer2_core::sandbox::store::SandboxEventStore;

use super::mongo_fixtures::reopen_fixture;

#[path = "receiver_epoch_mongo_tests.rs"]
mod receiver_epoch;
#[path = "mongo_refusal_tests.rs"]
mod refusals;

async fn take_over_reopen(store: &MongoSandboxStore, id: &SandboxId) {
    use crate::sandbox::worker::fenced_timeout::Confirmed;

    let shard = layer2_core::sandbox_shard_id(id.as_str());
    let phases = store.sandbox_phases("reviving");
    let current = store
        .read_admitted_sandbox_operation(id, shard)
        .await
        .unwrap()
        .unwrap();
    assert!(phases
        .release_displaced_operation_lease(&current)
        .await
        .unwrap());
    let expired = store
        .read_admitted_sandbox_operation(id, shard)
        .await
        .unwrap()
        .unwrap();
    let Confirmed::Applied(taken) = phases
        .claim_expired_operation(&expired, "next-worker", expired.owner_epoch + 1)
        .await
        .unwrap()
    else {
        panic!("the next worker must take over the admitted revival");
    };
    assert_eq!(taken.lease.op_id, current.lease.op_id);
    assert_eq!(taken.lease.op_fence, current.lease.op_fence + 1);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn only_an_ended_or_absent_holder_gives_a_live_operation_away() {
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use crate::store::{agent_ownership::MEMBERS, sandbox_transactions::MongoSandboxPhases};
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};

    let (client, name, store) = database().await;
    let request = reopen_fixture(&store, "sbx_holder_end").await;
    let id = &request.snapshot.retained.sandbox.id;
    store.admit_retained_reopen(request.clone()).await.unwrap();
    let shard = layer2_core::sandbox_shard_id(id.as_str());
    let phases = store.sandbox_phases("reviving");
    let held = store
        .read_admitted_sandbox_operation(id, shard)
        .await
        .unwrap()
        .unwrap();
    let holder = held.lease.owner_member.as_str();
    let now = phases.server_time_ms().await.unwrap();
    assert!(held.lease.lease_until_ms > now);
    let scope = |member| WorkScope {
        member_instance_id: member,
        protocol: PROTOCOL_VERSION,
        buckets: std::slice::from_ref(&shard),
        placement_revision: 1,
    };
    let (next, epoch) = ("next-worker", held.owner_epoch + 1);

    // A holder without the proof of its end keeps the live operation.
    for member in ["", holder] {
        assert!(!phases.is_member_terminated(member).await.unwrap());
    }
    let refused = phases
        .claim_terminated_owner_operation(&held, next, epoch)
        .await;
    assert_eq!(refused.unwrap(), Confirmed::Superseded);
    let refused = phases.claim_expired_operation(&held, next, epoch).await;
    assert_eq!(refused.unwrap(), Confirmed::Superseded);

    let members = client
        .database(&name)
        .collection::<mongodb::bson::Document>(MEMBERS);
    let ended = |at: i64| {
        doc! {
            "_id": holder,
            "terminated_by_incarnation": "fixture-replacement",
            "expires_at": mongodb::bson::DateTime::from_millis(at),
        }
    };
    members.insert_one(ended(now + 600_000)).await.unwrap();
    assert!(!phases.is_member_terminated(holder).await.unwrap());
    members
        .replace_one(doc! { "_id": holder }, ended(now - 1))
        .await
        .unwrap();
    assert!(phases.is_member_terminated(holder).await.unwrap());
    let owners = MongoSandboxPhases::terminated_candidate_owners(&store, &scope(next), now).await;
    assert_eq!(owners.unwrap(), [holder]);
    let owners = MongoSandboxPhases::terminated_candidate_owners(&store, &scope(holder), now).await;
    assert!(owners.unwrap().is_empty());
    let nowhere = WorkScope {
        buckets: &[],
        ..scope(next)
    };
    let owners = MongoSandboxPhases::terminated_candidate_owners(&store, &nowhere, now).await;
    assert!(owners.unwrap().is_empty());

    // The ended holder loses it at once, but never to itself.
    let refused = phases
        .claim_terminated_owner_operation(&held, holder, epoch)
        .await;
    assert_eq!(refused.unwrap(), Confirmed::Superseded);
    let claimed = phases
        .claim_terminated_owner_operation(&held, next, epoch)
        .await;
    let Confirmed::Applied(taken) = claimed.unwrap() else {
        panic!("the next worker must take the operation of an ended holder");
    };
    assert_eq!(taken.lease.owner_member, next);
    assert_eq!(taken.lease.op_fence, held.lease.op_fence + 1);

    // Only an operation that nobody holds can be claimed as unclaimed.
    let refused = phases
        .claim_unclaimed_operation(&taken, "third-worker", epoch + 1)
        .await;
    assert_eq!(refused.unwrap(), Confirmed::Superseded);
    store
        .sandboxes
        .update_one(
            doc! { "_id": id.as_str() },
            doc! { "$set": { "op_lease.owner_member": "unclaimed" } },
        )
        .await
        .unwrap();
    let absent = store
        .read_admitted_sandbox_operation(id, shard)
        .await
        .unwrap()
        .unwrap();
    let refused = phases
        .claim_unclaimed_operation(&absent, "unclaimed", epoch)
        .await;
    assert_eq!(refused.unwrap(), Confirmed::Superseded);
    let claimed = phases
        .claim_unclaimed_operation(&absent, "third-worker", absent.owner_epoch + 1)
        .await;
    let Confirmed::Applied(taken) = claimed.unwrap() else {
        panic!("an operation without a holder must be claimed at once");
    };
    assert_eq!(taken.lease.owner_member, "third-worker");
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retained_reopen_mongo_two_instances_preserve_receipt_and_old_reader_fields() {
    let (client, name, store) = database().await;
    let request = reopen_fixture(&store, "sbx_reopen_once").await;
    let id = &request.snapshot.retained.sandbox.id;
    let before = request.snapshot.retained.agents.clone();
    let second = MongoSandboxStore::open(&client, &name).await.unwrap();
    second.install_sandbox_admission_routing_fixture().unwrap();
    let (a, b) = tokio::join!(
        store.admit_retained_reopen(request.clone()),
        second.admit_retained_reopen(request.clone())
    );
    let accepted = a.unwrap();
    assert_eq!(accepted, b.unwrap());
    assert_eq!(store.sandbox_events(id, 0, 100).await.unwrap().len(), 1);
    for agent in &before {
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap().as_ref(),
            Some(agent)
        );
        assert_eq!(
            store
                .agent_log
                .count_documents(doc! {"agent_id": agent.id.as_str()})
                .await
                .unwrap(),
            3
        );
    }
    let receipt = store.retained_reopen_receipt(id).await.unwrap().unwrap();
    let parent = store.get_sandbox(id).await.unwrap().unwrap();
    assert_eq!(
        receipt.proof.expected_runtime,
        request.snapshot.retained.sandbox.runtime.clone().unwrap()
    );
    assert_eq!(
        parent.runtime.as_ref().unwrap().runtime_version,
        request.proof.expected_runtime.runtime_version
    );
    assert_eq!(
        parent.runtime.as_ref().unwrap().provision_generation,
        Some(2)
    );
    // A numbered takeover must preserve the original receipt.
    take_over_reopen(&second, id).await;
    assert_eq!(
        store.retained_reopen_receipt(id).await.unwrap().as_ref(),
        Some(&receipt)
    );
    assert_eq!(
        second.admit_retained_reopen(request.clone()).await.unwrap(),
        accepted
    );
    let mut different = request.clone();
    different.key_sha256 = "f".repeat(64);
    assert!(matches!(
        store.admit_retained_reopen(different).await,
        Err(SandboxStoreError::Conflict)
    ));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retained_reopen_mongo_abort_has_no_partial_fences_and_lost_commit_reconciles_exact_state()
{
    let (client, name, store) = database().await;
    let request = reopen_fixture(&store, "sbx_reopen_commit").await;
    let id = &request.snapshot.retained.sandbox.id;
    let mut session = client.start_session().await.unwrap();
    let scope = TransactionScope::start(&mut session).await.unwrap();
    assert!(matches!(
        transaction::apply_scoped(&store, &request, scope)
            .await
            .unwrap(),
        transaction::Applied::Commit { .. }
    ));
    session.abort_transaction().await.unwrap();
    assert_eq!(
        store.retained_reopen_snapshot(id).await.unwrap(),
        request.snapshot
    );
    assert!(store.retained_reopen_receipt(id).await.unwrap().is_none());
    assert_eq!(store.sandbox_events(id, 0, 100).await.unwrap().len(), 0);
    for agent in &request.snapshot.retained.agents {
        let row = store
            .agents
            .find_one(doc! {"_id": agent.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        assert!(!row.contains_key("sandbox_recovery_fence"));
    }
    let scope = TransactionScope::start(&mut session).await.unwrap();
    let transaction::Applied::Commit {
        receipt,
        event,
        repeat,
    } = transaction::apply_scoped(&store, &request, scope)
        .await
        .unwrap()
    else {
        panic!("expected write");
    };
    session.commit_transaction().await.unwrap();
    let time = session.operation_time().unwrap();
    // Simulate lost reply, then progress by another worker before reconciliation.
    take_over_reopen(&store, id).await;
    transaction::reconcile(&store, &receipt, &event, time, repeat)
        .await
        .unwrap();
    let mut wrong = (*receipt).clone();
    wrong.result_sha256 = "0".repeat(64);
    assert!(transaction::reconcile(&store, &wrong, &event, time, repeat)
        .await
        .is_err());
    assert_eq!(
        store.admit_retained_reopen(request).await.unwrap(),
        receipt.accepted
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retained_reopen_mongo_refuses_durable_changes_after_native_observation() {
    let (client, name, store) = database().await;
    for change in ["parent", "agent", "workspace", "worktree", "log", "remove"] {
        let request = reopen_fixture(&store, &format!("sbx_reopen_{change}")).await;
        let id = &request.snapshot.retained.sandbox.id;
        let agent = &request.snapshot.retained.agents[0];
        match change {
            "parent" => {
                store
                    .sandboxes
                    .update_one(
                        doc! {"_id": id.as_str()},
                        doc! {"$inc": {"revision": 1_i64, "record.revision": 1_i64}},
                    )
                    .await
                    .unwrap();
            }
            "agent" => {
                store
                    .agents
                    .update_one(
                        doc! {"_id": agent.id.as_str()},
                        doc! {"$inc": {"revision": 1_i64, "record.revision": 1_i64}},
                    )
                    .await
                    .unwrap();
            }
            "workspace" => {
                store
                    .workspaces
                    .update_one(
                        doc! {"_id": agent.workspace_id.as_str()},
                        doc! {"$inc": {"revision": 1_i64, "record.revision": 1_i64}},
                    )
                    .await
                    .unwrap();
            }
            "worktree" => {
                store
                    .worktrees
                    .update_one(
                        doc! {"_id": agent.worktree_id.as_str()},
                        doc! {"$inc": {"revision": 1_i64, "record.revision": 1_i64}},
                    )
                    .await
                    .unwrap();
            }
            "log" => {
                store.agent_log.update_one(doc! {"agent_id": agent.id.as_str(), "seq": 3_i64}, doc! {"$set": {"record.appended_at": "2026-09-05T00:31:00Z", "appended_at": "2026-09-05T00:31:00Z"}}).await.unwrap();
            }
            "remove" => {
                store
                    .sandboxes
                    .update_one(
                        doc! {"_id": id.as_str()},
                        doc! {"$set": {"channel_reuse_cleanup_execution": {"fence": 1_i64}}},
                    )
                    .await
                    .unwrap();
            }
            _ => unreachable!(),
        }
        assert!(
            store.admit_retained_reopen(request.clone()).await.is_err(),
            "{change}"
        );
        assert!(
            store.retained_reopen_receipt(id).await.unwrap().is_none(),
            "{change}"
        );
        assert!(store.sandbox_events(id, 0, 100).await.unwrap().is_empty());
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set and the layer4-runtime ownership test executable"]
async fn owner_epoch_retained_recovery() {
    use crate::dependency_test_support::owner_epoch_contract::{
        assert_replacement_authorized, bind_admitted_replacement, owner, seed_owner_epoch,
    };

    let (client, name, store) = database().await;
    let request = reopen_fixture(&store, "sbx_retained_owner_epoch").await;
    let before = request.snapshot.retained.sandbox.clone();
    seed_owner_epoch(&client, &name, &before, 7).await;
    store.admit_retained_reopen(request).await.unwrap();
    let admitted = store.get_sandbox(&before.id).await.unwrap().unwrap();
    let operation = store
        .read_admitted_sandbox_operation(
            &before.id,
            layer2_core::sandbox_shard_id(before.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    let member = &operation.lease.owner_member;
    let previous = owner(&before, member, 7, before.runtime.as_ref().unwrap());
    let next = owner(
        &admitted,
        member,
        operation.owner_epoch,
        admitted.runtime.as_ref().unwrap(),
    );
    let next = bind_admitted_replacement(
        &store,
        &operation,
        before.runtime.as_ref().unwrap(),
        &previous,
        next,
    )
    .await;
    client.database(&name).drop().await.unwrap();
    assert_replacement_authorized(previous, next);
}
