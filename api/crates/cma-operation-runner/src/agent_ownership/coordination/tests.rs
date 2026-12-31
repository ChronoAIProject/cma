use super::test_support::MemoryOwnershipStore;
use super::*;
use cma_types::{AgentId, SandboxId};

fn member(id: &str) -> Member {
    Member {
        instance_id: id.into(),
        protocol: PROTOCOL_VERSION,
        relay_address: format!("http://{id}:8080"),
        expires_at_ms: 30_000,
        draining: false,
        owned_agents: 0,
        max_owned_agents: 256,
    }
}

fn membership(ids: &[&str]) -> Membership {
    Membership {
        now_ms: 1,
        members: ids.iter().map(|id| member(id)).collect(),
    }
}

#[test]
fn member_claim_needs_live_compatible_nondraining_capacity() {
    let mut eligible = member("manager");
    eligible.expires_at_ms = 10;
    eligible.max_owned_agents = 1;
    assert!(eligible.can_claim(9));
    assert!(!eligible.can_claim(10));
    eligible.owned_agents = 1;
    assert!(!eligible.can_claim(9));
    eligible.owned_agents = 0;
    eligible.draining = true;
    assert!(!eligible.can_claim(9));
    eligible.draining = false;
    eligible.protocol += 1;
    assert!(!eligible.can_claim(9));
}

fn winner(store: &MemoryOwnershipStore, parent: &SandboxId, membership: &Membership) -> String {
    store
        .preferred_member(parent, membership)
        .unwrap()
        .unwrap()
        .instance_id
        .clone()
}

#[tokio::test]
async fn full_parent_member_refuses_claim_without_rerouting() {
    let store = MemoryOwnershipStore::at_fixed_time(1);
    let parent = SandboxId("parent".into());
    let assigned = winner(&store, &parent, &membership(&["a", "b"]));
    let other = if assigned == "a" { "b" } else { "a" };
    let mut full = member(&assigned);
    full.max_owned_agents = 1;
    store.register(full).await.unwrap();
    store.register(member(other)).await.unwrap();
    let incumbent = AgentId("incumbent".into());
    store.set_parent(incumbent.clone(), parent.clone());
    let lease = store.acquire(&incumbent, &assigned).await.unwrap().unwrap();
    let new = AgentId("new".into());
    store.set_parent(new.clone(), parent);
    assert!(store.acquire(&new, &assigned).await.unwrap().is_none());
    assert!(store.acquire(&new, other).await.unwrap().is_none());
    assert!(store.acquire(&incumbent, other).await.unwrap().is_none());
    assert_eq!(
        store.acquire(&incumbent, &assigned).await.unwrap(),
        Some(lease)
    );
}

#[tokio::test(start_paused = true)]
async fn cooperative_handoff_reaches_the_fifth_owner_while_four_remain_busy() {
    for policy in [
        MaintenancePolicy::Legacy,
        MaintenancePolicy::ContainFailures,
    ] {
        let store = std::sync::Arc::new(MemoryOwnershipStore::at_fixed_time(1));
        let parent = SandboxId("handoff-parent".into());
        let destination = winner(&store, &parent, &membership(&["a", "b"]));
        let incumbent = if destination == "a" { "b" } else { "a" };
        let coordinator = OwnershipCoordinator::register_with_policy(
            store.clone(),
            member(incumbent),
            false,
            policy,
        )
        .await
        .unwrap();
        let mut owners = Vec::new();
        for i in 0..5 {
            let id = AgentId(format!("agent-{i}"));
            store.set_parent(id.clone(), parent.clone());
            owners.push(coordinator.acquire(&id).await.unwrap().unwrap());
        }
        store.register(member(&destination)).await.unwrap();
        let busy: Vec<_> = owners[..4]
            .iter()
            .map(|owner| owner.admit_work().unwrap())
            .collect();
        let mut eligible = None;
        for _ in 0..2 {
            let hints = coordinator.maintain().await.unwrap();
            assert!(hints.len() <= 4);
            if let Some(candidate) = hints.into_iter().find(|owner| !owner.has_active_work()) {
                eligible = Some(candidate);
                break;
            }
            tokio::time::advance(std::time::Duration::from_millis(HEARTBEAT_INTERVAL_MS)).await;
        }
        let candidate = eligible.expect("busy owners cannot monopolize the bounded handoff list");
        assert!(std::sync::Arc::ptr_eq(&candidate, &owners[4]));
        coordinator
            .handoff(&candidate, async { Ok(()) })
            .await
            .unwrap();
        let moved = store
            .acquire(&candidate.token.agent_id, &destination)
            .await
            .unwrap()
            .unwrap();
        assert!(moved.token.epoch > candidate.token.epoch);
        assert!(owners[..4].iter().all(|owner| owner.is_current()));
        drop(busy);
    }
}

#[tokio::test(start_paused = true)]
async fn cooperative_handoff_waits_for_capacity_on_the_parent_member() {
    for policy in [
        MaintenancePolicy::Legacy,
        MaintenancePolicy::ContainFailures,
    ] {
        let store = std::sync::Arc::new(MemoryOwnershipStore::at_fixed_time(1));
        let parent = SandboxId("handoff-parent".into());
        let destination = winner(&store, &parent, &membership(&["a", "b"]));
        let incumbent = if destination == "a" { "b" } else { "a" };
        let coordinator = OwnershipCoordinator::register_with_policy(
            store.clone(),
            member(incumbent),
            false,
            policy,
        )
        .await
        .unwrap();
        let agent = AgentId("retained-agent".into());
        store.set_parent(agent.clone(), parent.clone());
        let authority = coordinator.acquire(&agent).await.unwrap().unwrap();

        let mut peer = member(&destination);
        peer.max_owned_agents = 1;
        store.register(peer).await.unwrap();
        let filler = AgentId("filler".into());
        store.set_parent(filler.clone(), parent.clone());
        let filler = store.acquire(&filler, &destination).await.unwrap().unwrap();
        assert_eq!(
            winner(&store, &parent, &store.membership().await.unwrap()),
            destination
        );
        let MaintenanceStep::Confirmed { hints, next_at } =
            coordinator.maintain_step().await.unwrap()
        else {
            panic!("the incumbent should confirm the full destination membership");
        };
        assert!(hints.is_empty());
        assert!(authority.is_current());
        assert_eq!(
            store.owner(&agent).await.unwrap().unwrap().token,
            authority.token
        );

        store.release(&filler.token).await.unwrap();
        assert_eq!(
            winner(&store, &parent, &store.membership().await.unwrap()),
            destination
        );
        tokio::time::sleep_until(next_at).await;
        let handoffs = coordinator.maintain().await.unwrap();
        let [candidate] = handoffs.as_slice() else {
            panic!("the incumbent should be eligible for handoff");
        };
        assert!(std::sync::Arc::ptr_eq(candidate, &authority));
        coordinator
            .handoff(candidate, async { Ok(()) })
            .await
            .unwrap();
        let replacement = store.acquire(&agent, &destination).await.unwrap().unwrap();
        assert_eq!(replacement.token.instance_id, destination);
        assert!(replacement.token.epoch > authority.token.epoch);
    }
}

#[test]
fn incompatible_live_protocol_blocks_the_entire_membership_until_expiry() {
    let store = MemoryOwnershipStore::at_fixed_time(1);
    let parent = SandboxId("sandbox".into());
    let mut members = membership(&["old", "new"]);
    members.members[1].protocol += 1;
    members.members[1].draining = true;
    assert_eq!(
        store.preferred_member(&parent, &members),
        Err(OwnershipError::IncompatibleProtocol)
    );
    members.members[1].expires_at_ms = members.now_ms;
    assert_eq!(winner(&store, &parent, &members), "old");
}

#[tokio::test]
async fn agents_in_one_persisted_parent_acquire_from_the_same_member() {
    for policy in [
        MaintenancePolicy::Legacy,
        MaintenancePolicy::ContainFailures,
    ] {
        let store = std::sync::Arc::new(MemoryOwnershipStore::at_fixed_time(1));
        let a =
            OwnershipCoordinator::register_with_policy(store.clone(), member("a"), false, policy)
                .await
                .unwrap();
        let b =
            OwnershipCoordinator::register_with_policy(store.clone(), member("b"), false, policy)
                .await
                .unwrap();
        let parent = SandboxId("shared-parent".into());
        let selected = winner(&store, &parent, &store.membership().await.unwrap());
        let (owner, peer) = if selected == "a" { (a, b) } else { (b, a) };
        for index in 0..2 {
            let id = AgentId(format!("same-parent-{index}"));
            store.set_parent(id.clone(), parent.clone());
            let target = store.placement_target(&id).await.unwrap().unwrap();
            assert_eq!(target.sandbox_id, parent);
            assert!(peer.acquire_target(&target).await.unwrap().is_none());
            let authority = if index == 0 {
                owner.acquire_target(&target).await.unwrap().unwrap()
            } else {
                owner.acquire(&id).await.unwrap().unwrap()
            };
            assert_eq!(authority.token.instance_id, selected);
            assert_eq!(authority.placement_target(), Some(&target));
            let forged = AgentPlacementTarget {
                sandbox_id: SandboxId("other-parent".into()),
                ..target.clone()
            };
            assert!(matches!(
                owner.acquire_target(&forged).await,
                Err(OwnershipError::Stale)
            ));
            // A wake at a peer or a stale parent must not displace or poison
            // the matching owner's next scheduled control.
            assert!(peer.acquire_target(&target).await.unwrap().is_none());
            let retained = owner.acquire_target(&target).await.unwrap().unwrap();
            assert!(std::sync::Arc::ptr_eq(&retained, &authority));
            assert_eq!(
                retained.run(async { execution_owner() }).await.unwrap(),
                Some(authority.token.clone())
            );
        }
    }
}
