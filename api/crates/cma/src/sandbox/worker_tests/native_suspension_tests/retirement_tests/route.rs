use super::*;

pub(super) async fn exercise_owned_route_retirement(check_rollback: bool) {
    use crate::sandbox::worker_tests::base_retirement::retirement_snapshot;
    use crate::store::outbox_debts::UnbindTarget;
    use layer2_core::sandbox::binding::{BindingState, BindingStore};
    use layer2_core::sandbox::store::WorktreeStore;
    use layer2_core::sandbox::{Worktree, WorktreeStatus};

    let (database, store) = crate::store::MongoSandboxStore::open_routed_retirement_fixture().await;
    let member = store
        .seed_native_retirement_fixture("sbx_unreachable_retire")
        .await;
    let parent = store
        .get_sandbox(&member.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let member = store
        .seed_native_retirement_fixture("sbx_other_retire")
        .await;
    let sibling = store
        .get_sandbox(&member.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let (bot, route) = store
        .seed_b5_owned_route(&database, &parent, "retiring", "a")
        .await;
    let (other_bot, other_route) = store
        .seed_b5_owned_route(&database, &sibling, "sibling", "b")
        .await;
    seed_prepared_mint(
        &database,
        &parent,
        "mint_00000000-0000-4000-8000-000000000022",
    )
    .await;

    let now = SystemTime::now();
    let mut agent = lifecycle_queue_tests::ready_agent(&parent, now);
    let workspace = lifecycle_recovery_tests::workspace_for(&agent, now);
    store.create_workspace(workspace.clone()).await.unwrap();
    let mut commands = Vec::new();
    for (name, startup) in [("queued", false), ("starting", true)] {
        agent.id = layer2_core::AgentId::generate();
        agent.worktree_id = layer2_core::WorktreeId::generate();
        agent.creation_key = format!("fixture-{name}");
        agent.conversation.conversation_id = Some(format!("fixture-{name}-conversation"));
        agent.conversation.runtime_generation =
            parent.runtime.as_ref().unwrap().provision_generation;
        store
            .create_worktree(Worktree {
                id: agent.worktree_id.clone(),
                workspace_id: workspace.id.clone(),
                sandbox_id: parent.id.clone(),
                owner: parent.owner.clone(),
                name: name.into(),
                path: format!("{}/.worktrees/{name}", workspace.path),
                branch: format!("cma/{name}"),
                base_commit: "a".repeat(40),
                status: WorktreeStatus::Ready,
                agent_id: Some(agent.id.clone()),
                revision: 1,
            })
            .await
            .unwrap();
        store.create_agent(agent.clone()).await.unwrap();
        let command = store.seed_b5_command(&parent, &agent, startup).await;
        commands.push(command.receipt.envelope.command_id);
        if startup {
            let mut starting = agent.clone();
            starting.status = AgentStatus::Starting;
            starting.work.ready_at = rfc3339_at(now);
            store.seed_b5_claimed_start(&starting).await;
        }
    }

    let bots = database.collection::<Document>("bots");
    let read_bot = |id: &str| bots.find_one(doc! { "_id": id });
    let before_bot = read_bot(&bot).await.unwrap().unwrap();
    let sibling_bot = read_bot(&other_bot).await.unwrap().unwrap();
    let before_binding = store.binding(&route.binding_id).await.unwrap().unwrap();
    let sibling_binding = store
        .binding(&other_route.binding_id)
        .await
        .unwrap()
        .unwrap();
    let before = retirement_snapshot(&database, &parent).await;
    assert!(before.debts.is_empty());
    assert_eq!(before.hierarchy["agents"].len(), 2);
    assert_eq!(before.hierarchy["worktrees"].len(), 2);
    let before_commands = &before.hierarchy["agent_commands"];
    assert_eq!(before_commands.len(), 2);
    assert!(before_commands
        .iter()
        .any(|row| row.get_str("status").unwrap() == "pending_startup"));
    let capacity = store.owner_capacity(&parent.owner).await.unwrap();
    assert_eq!(capacity.counts, [(parent.status, 2)]);
    assert_eq!(capacity.retiring_released, 0);
    let request = RetireRequest {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: "fixture-retire-routed",
        member: MEMBER,
        now_ms: mongodb::bson::DateTime::now().timestamp_millis(),
    };
    if check_rollback {
        assert_seal_rollback(&database, &store, &parent, &request).await;
        assert_eq!(read_bot(&bot).await.unwrap(), Some(before_bot));
        assert_eq!(
            store.binding(&route.binding_id).await.unwrap(),
            Some(before_binding.clone())
        );
    }
    let mut wakes = Vec::new();
    let RetirementOutcome::Sealed(receipt) = store
        .seal_retirement_with_wake(&request, |id, _| wakes.push(id.clone()))
        .await
        .unwrap()
    else {
        panic!("expected a fresh retirement seal");
    };
    assert_eq!(wakes.as_slice(), std::slice::from_ref(&parent.id));
    let retained = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(
        retained.status,
        layer2_core::sandbox::SandboxStatus::Retiring
    );
    assert_eq!(retained.runtime, parent.runtime);
    let retired_binding = store.binding(&route.binding_id).await.unwrap().unwrap();
    assert_eq!(retired_binding.state, BindingState::Retired);
    assert_eq!(retired_binding.revision, before_binding.revision + 1);
    let sealed_bot = read_bot(&bot).await.unwrap().unwrap();
    assert_eq!(sealed_bot.get_i64("route_retirement_sequence").unwrap(), 1);
    assert_eq!(read_bot(&other_bot).await.unwrap(), Some(sibling_bot));
    assert_eq!(
        store.binding(&other_route.binding_id).await.unwrap(),
        Some(sibling_binding)
    );

    let committed = retirement_snapshot(&database, &parent).await;
    assert_eq!(receipt.op_fence, 1);
    assert!(committed.parent.get_bool("owner_slot_released").unwrap());
    assert_eq!(
        committed.quota.as_ref().unwrap().get_i64("fence").unwrap(),
        1
    );
    let capacity = store.owner_capacity(&parent.owner).await.unwrap();
    assert_eq!(capacity.counts, [(parent.status, 1)]);
    assert_eq!(capacity.retiring_released, 1);
    for (collection, status, count) in [
        ("workspaces", "removed", 1),
        ("worktrees", "removed", 2),
        ("agents", "deleted", 2),
        ("agent_commands", "interrupted", 2),
    ] {
        let rows = &committed.hierarchy[collection];
        assert_eq!(rows.len(), count);
        assert!(rows
            .iter()
            .all(|row| row.get_str("status").unwrap() == status));
    }
    assert!(commands
        .iter()
        .all(|id| committed.hierarchy["agent_commands"]
            .iter()
            .any(|row| row.get_str("_id").unwrap() == id.as_str())));
    assert_eq!(committed.debts.len(), 3);
    let keys = DeterministicKeyTree::new(parent.id.as_str(), &receipt.op_id, receipt.op_fence);
    for kind in [
        CompensationDebtKind::CredentialRevoke,
        CompensationDebtKind::ChannelUnbind,
        CompensationDebtKind::HomeStorageRelease,
    ] {
        let key = keys.compensation_debt_key(kind);
        let row = committed
            .debts
            .iter()
            .find(|row| row.get_str("_id").unwrap() == key)
            .unwrap();
        assert_eq!(row.get_str("op_id").unwrap(), request.op_id);
        assert_eq!(
            row.get_i64("op_fence").unwrap(),
            i64::try_from(receipt.op_fence).unwrap()
        );
        assert_eq!(row.get_str("status").unwrap(), "pending");
        if kind == CompensationDebtKind::ChannelUnbind {
            let targets = row
                .get_document("payload")
                .unwrap()
                .get_array("targets")
                .unwrap();
            let targets: Vec<UnbindTarget> =
                mongodb::bson::deserialize_from_bson(mongodb::bson::Bson::Array(targets.clone()))
                    .unwrap();
            assert_eq!(targets.as_slice(), std::slice::from_ref(&route));
        }
    }
    assert_eq!(
        store.seal_retirement(&request).await.unwrap(),
        RetirementOutcome::Replayed(receipt)
    );
    assert_eq!(retirement_snapshot(&database, &parent).await, committed);
    assert_eq!(read_bot(&bot).await.unwrap(), Some(sealed_bot));
    assert_eq!(
        store.binding(&route.binding_id).await.unwrap(),
        Some(retired_binding)
    );
    database.drop().await.unwrap();
}
