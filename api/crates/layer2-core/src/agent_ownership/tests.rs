use super::test_support::{fixture_parent_candidates, MemoryOwnershipStore};
use super::*;
use crate::{AgentId, SandboxId};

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

fn winner(parent: &SandboxId, membership: &Membership) -> String {
    fixture_parent_candidates(parent, membership, None).unwrap()[0]
        .instance_id
        .clone()
}

#[test]
fn placement_is_order_independent_for_two_three_and_five_instances() {
    for ids in [
        vec!["a", "b"],
        vec!["a", "b", "c"],
        vec!["a", "b", "c", "d", "e"],
    ] {
        let before = membership(&ids);
        let mut reordered = before.clone();
        reordered.members.reverse();
        let mut counts = std::collections::BTreeMap::<String, usize>::new();
        for index in 0..2_000 {
            let parent = SandboxId(format!("agent-{index}"));
            let selected = winner(&parent, &before);
            assert_eq!(selected, winner(&parent, &reordered));
            *counts.entry(selected).or_default() += 1;
        }
        assert_eq!(counts.len(), ids.len());
        for count in counts.values() {
            // Guard against accidentally pinning nearly all work to one member.
            assert!(*count > 1_000 / ids.len());
            assert!(*count < 3_000 / ids.len());
        }
    }
}

#[test]
fn scale_up_moves_only_to_new_member_and_scale_down_only_from_departed_member() {
    let two = membership(&["a", "b"]);
    let three = membership(&["a", "b", "c"]);
    let mut moved = 0;
    for index in 0..1_000 {
        let parent = SandboxId(format!("agent-{index}"));
        let before = winner(&parent, &two);
        let after = winner(&parent, &three);
        if before != after {
            assert_eq!(after, "c");
            moved += 1;
        }
        if after != "c" {
            assert_eq!(winner(&parent, &two), after);
        }
    }
    assert!((250..450).contains(&moved));
}

#[test]
fn expired_draining_and_full_members_cannot_receive_new_claims() {
    let mut members = membership(&["expired", "draining", "full", "available"]);
    members.members[0].expires_at_ms = members.now_ms;
    members.members[1].draining = true;
    members.members[2].owned_agents = 256;
    let parent = SandboxId("agent".into());
    let available = fixture_parent_candidates(&parent, &members, None).unwrap();
    assert_eq!(available.len(), 1);
    assert_eq!(available[0].instance_id, "available");
    let with_current = fixture_parent_candidates(&parent, &members, Some("full")).unwrap();
    assert_eq!(with_current.len(), 2);
    members.members[3].owned_agents = 256;
    assert!(fixture_parent_candidates(&parent, &members, None)
        .unwrap()
        .is_empty());
}

#[test]
fn incompatible_live_protocol_blocks_the_entire_membership_until_expiry() {
    let mut members = membership(&["old", "new"]);
    members.members[1].protocol += 1;
    members.members[1].draining = true;
    assert_eq!(
        fixture_parent_candidates(&SandboxId("sandbox".into()), &members, None),
        Err(OwnershipError::IncompatibleProtocol)
    );
    members.members[1].expires_at_ms = members.now_ms;
    assert_eq!(winner(&SandboxId("sandbox".into()), &members), "old");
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
        let selected = winner(&parent, &store.membership().await.unwrap());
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
                ..target
            };
            assert!(matches!(
                owner.acquire_target(&forged).await,
                Err(OwnershipError::Stale)
            ));
        }
    }
}
