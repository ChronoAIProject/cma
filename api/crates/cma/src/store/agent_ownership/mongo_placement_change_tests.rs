use super::*;
use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::execution_tests::composed_with_input;
use layer2_core::agent_ownership::MaintenancePolicy;
use layer2_core::sandbox::store::PageRequest;
use std::sync::atomic::Ordering;

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn queued_prompt_remains_discoverable_across_live_owner_scale_out() {
    for policy in [
        MaintenancePolicy::Legacy,
        MaintenancePolicy::ContainFailures,
    ] {
        for crash in [false, true] {
            scale_out(policy, crash).await;
        }
    }
}

async fn scale_out(policy: MaintenancePolicy, crash: bool) {
    let (client, name, off) = database().await;
    let (_, agent, parent, _, _) = composed_with_input(
        &client,
        &name,
        layer3_adapter::ConversationInputSender::spawn(4, |_| async { Ok(()) }),
        "conversation-scale".into(),
    )
    .await;
    let store = off.enable_agent_ownership("member-0".into()).await.unwrap();
    let ownership = store.agent_ownership.as_ref().unwrap();
    // Register the eventual preferred member last, forcing a live handoff.
    let after = Membership {
        now_ms: 0,
        members: (0..6)
            .map(|i| Member {
                expires_at_ms: 1,
                ..member(&format!("member-{i}"))
            })
            .collect(),
    };
    let added = preferred_member(&parent.id, &after)
        .unwrap()
        .unwrap()
        .instance_id
        .clone();
    let mut coordinators = Vec::new();
    let register = |id: &str| {
        OwnershipCoordinator::register_with_policy(ownership.clone(), member(id), true, policy)
    };
    for manager in after.members.iter().filter(|m| m.instance_id != added) {
        coordinators.push(register(&manager.instance_id).await.unwrap());
    }
    store.fixture_agent_placement(&agent).await;
    let first = acquire(&store, &coordinators, &agent).await;
    let prior = &first.token.instance_id;
    coordinators.push(register(&added).await.unwrap());
    let next = preferred(ownership, &agent.id).await;
    assert_eq!(next, added);
    let message = store
        .receiver_fixture_message(&agent, &parent, "followup")
        .await;
    let mut workers = Vec::new();
    for coordinator in &coordinators {
        let hints = coordinator.maintain().await.unwrap();
        assert_eq!(hints.len(), usize::from(coordinator.instance_id == *prior));
        let mut local = store.clone();
        local.agent_manager_instance = Some(coordinator.instance_id.clone());
        let (worker, sends) = Arc::new(local).receiver_fixture_worker(&agent, coordinator.clone());
        workers.push((coordinator, worker, sends));
    }
    let request = PageRequest::new(20, None).unwrap();
    let id = &message.receipt.envelope.command_id;
    for (coordinator, worker, _) in &workers {
        let page = worker.discover_scheduled(&request).await.unwrap().page;
        assert_eq!(
            page.items.iter().any(|item| &item.id == id),
            coordinator.instance_id == *prior
        );
    }
    let original = coordinators
        .iter()
        .find(|c| c.instance_id == *prior)
        .unwrap();
    if crash {
        expire(ownership, &first.token).await;
    } else {
        original.handoff(&first, async { Ok(()) }).await.unwrap();
    }
    for (coordinator, worker, _) in &workers {
        if crash && coordinator.instance_id == *prior {
            continue;
        }
        let page = worker.discover_scheduled(&request).await.unwrap().page;
        assert_eq!(
            page.items.iter().any(|item| &item.id == id),
            coordinator.instance_id == next
        );
    }
    let (_, worker, sends) = workers
        .iter()
        .find(|(c, _, _)| c.instance_id == next)
        .unwrap();
    worker.run_scheduled(id).await.unwrap();
    assert_eq!(sends.load(Ordering::SeqCst), 1);
    let current = ownership.owner(&agent.id).await.unwrap().unwrap();
    assert_eq!(current.token.instance_id, next);
    assert_eq!(current.token.epoch, first.token.epoch + 1);
    ownership.release(&first.token).await.unwrap();
    ownership.check(&current.token).await.unwrap();
    client.database(&name).drop().await.unwrap();
}
