use cma_operation_runner::routing::{
    eligible_members, grant_scope_matches, is_rank_zero, lifecycle_wake_generation,
    membership_publication, renewal_scope_matches, running_placement_holds, select_routing_members,
    snapshot_publication, takeover_scope_contains, topology_plan, valid_routing_identity,
    work_scope, Publication, TopologyPlan,
};
use cma_sandbox_domain::{
    ownership::{Member, Membership, OwnershipError, PROTOCOL_VERSION},
    placement::WorkScope,
};

fn member(instance_id: &str, protocol: u32) -> Member {
    Member {
        instance_id: instance_id.into(),
        protocol,
        relay_address: "http://example.invalid".into(),
        expires_at_ms: 21,
        draining: false,
        owned_agents: 3,
        max_owned_agents: 3,
    }
}

#[test]
fn acquired_agent_custody_requires_original_placement_and_scoped_owner() {
    use cma_operation_runner::ownership::{AcquisitionPlacement, OwnerIdentity};
    use cma_operation_runner::routing::acquired_agent_custody_matches;
    use cma_types::{AgentId, SandboxId};

    let agent = AgentId("agent".into());
    let sandbox = SandboxId("sandbox".into());
    let foreign_agent = AgentId("other".into());
    let foreign_sandbox = SandboxId("different".into());
    let placement = AcquisitionPlacement {
        agent: &agent,
        sandbox: &sandbox,
    };
    let wrong_agent = AcquisitionPlacement {
        agent: &foreign_agent,
        ..placement
    };
    let wrong_sandbox = AcquisitionPlacement {
        sandbox: &foreign_sandbox,
        ..placement
    };
    let scope = WorkScope {
        member_instance_id: "member",
        protocol: u32::MAX,
        buckets: &[],
        placement_revision: 8,
    };
    let owner = OwnerIdentity {
        agent_id: "agent",
        instance_id: "member",
        epoch: 0,
        protocol: u32::MAX,
    };
    for (captured, token, accepted) in [
        (Some(placement), owner, true),
        (None, owner, false),
        (Some(wrong_agent), owner, false),
        (Some(wrong_sandbox), owner, false),
        (
            Some(placement),
            OwnerIdentity { agent_id: "other", ..owner },
            false,
        ),
        (
            Some(placement),
            OwnerIdentity { instance_id: "other", ..owner },
            false,
        ),
        (
            Some(placement),
            OwnerIdentity { protocol: u32::MAX - 1, ..owner },
            false,
        ),
    ] {
        assert_eq!(
            acquired_agent_custody_matches(placement, captured, token, &scope),
            accepted
        );
    }
}

#[test]
fn running_placement_uses_the_canonical_shard_at_the_current_revision() {
    for revision in [7, 8] {
        let scope = WorkScope {
            member_instance_id: "member",
            protocol: PROTOCOL_VERSION,
            buckets: &[2, 3],
            placement_revision: revision,
        };
        assert!(running_placement_holds(&scope, "member", 3, 3));
        assert!(!running_placement_holds(&scope, "other", 3, 3));
        assert!(!running_placement_holds(&scope, "member", 2, 3));
        assert!(!running_placement_holds(&scope, "member", 4, 4));
    }
}

#[test]
fn running_agent_requires_the_current_owner_protocol_and_bucket() {
    use cma_operation_runner::ownership::OwnerIdentity;
    use cma_operation_runner::routing::running_agent_custody_matches;

    let original = OwnerIdentity {
        agent_id: "agent",
        instance_id: "member",
        epoch: 8,
        protocol: 3,
    };
    let other_member = OwnerIdentity {
        instance_id: "other",
        ..original
    };
    let other_protocol = OwnerIdentity {
        protocol: 4,
        ..original
    };
    let other_member_and_protocol = OwnerIdentity {
        protocol: 4,
        ..other_member
    };
    let scopes: &[&[u16]] = &[&[], &[2], &[2, 3], &[3, 2, 3], &[4, 3, 2]];

    for placement_revision in [7, 8, 9] {
        for &buckets in scopes {
            let scope = WorkScope {
                member_instance_id: original.instance_id,
                protocol: original.protocol,
                buckets,
                placement_revision,
            };
            for owner in [original, other_member, other_protocol, other_member_and_protocol] {
                for (recorded, canonical) in [(2, 2), (3, 3), (4, 4), (2, 3)] {
                    let previous = scope.member_instance_id == owner.instance_id
                        && scope.protocol == owner.protocol
                        && recorded == canonical
                        && scope.buckets.binary_search(&recorded).is_ok();
                    assert_eq!(
                        running_agent_custody_matches(&scope, owner, recorded, canonical),
                        previous,
                    );
                }
            }
        }
    }
}

#[test]
fn publication_drains_before_repeat_and_rejects_a_regression() {
    assert_eq!(
        membership_publication(true, Some((7, 3)), 7, 3),
        Publication::Refuse
    );
    assert_eq!(
        membership_publication(false, Some((7, 3)), 7, 3),
        Publication::Keep
    );
    for (sequence, generation) in [(7, 4), (6, 3), (8, 2)] {
        assert_eq!(
            membership_publication(false, Some((7, 3)), sequence, generation),
            Publication::Refuse
        );
    }
    assert_eq!(
        membership_publication(false, Some((7, 3)), 8, 3),
        Publication::Apply
    );
    assert_eq!(
        membership_publication(false, None, 0, 0),
        Publication::Apply
    );
}

#[test]
fn topology_reuses_exact_order_and_requires_a_generation_change_for_reassignment() {
    let original = [member("a", 1), member("b", 1)];
    let changed_capacity = [
        Member {
            owned_agents: 0,
            ..member("a", 1)
        },
        member("b", 1),
    ];
    assert_eq!(topology_plan(None, &original, 3, 3), TopologyPlan::Rebuild);
    assert_eq!(
        topology_plan(Some(&original), &changed_capacity, 3, 3),
        TopologyPlan::Reuse { revised: false }
    );
    assert_eq!(
        topology_plan(Some(&original), &changed_capacity, 3, 4),
        TopologyPlan::Reuse { revised: true }
    );
    assert_eq!(
        topology_plan(Some(&original), &original[..1], 3, 3),
        TopologyPlan::Refuse
    );
    let reordered = [member("b", 1), member("a", 1)];
    assert_eq!(
        topology_plan(Some(&original), &reordered, 3, 3),
        TopologyPlan::Refuse
    );
    assert_eq!(
        topology_plan(Some(&original), &reordered, 3, 4),
        TopologyPlan::Rebuild
    );
}

#[test]
fn snapshot_refresh_refuses_regressions_and_keeps_exact_repeats() {
    for (assigned, next, generation) in [(false, 6, 3), (true, 4, 3), (true, 6, 2), (true, 6, 4)] {
        assert_eq!(
            snapshot_publication(assigned, 5, 3, next, generation),
            Publication::Refuse
        );
    }
    assert_eq!(snapshot_publication(true, 5, 3, 5, 3), Publication::Keep);
    assert_eq!(snapshot_publication(true, 5, 3, 6, 3), Publication::Apply);
}

#[test]
fn lifecycle_wake_retains_only_a_newer_local_generation() {
    let wake = lifecycle_wake_generation;
    assert_eq!(wake(true, true, None, 0), Some(0));
    assert_eq!(wake(true, true, Some(3), 4), Some(4));
    assert_eq!(wake(true, true, Some(3), 3), None);
    assert_eq!(wake(true, true, Some(3), 2), None);
    assert_eq!(wake(false, true, None, 4), None);
    assert_eq!(wake(true, false, None, 4), None);
}

#[test]
fn ordered_selection_refuses_invalid_identity_before_dropping_members() {
    let a = member("a", 1);
    let b = Member {
        draining: true,
        ..member("b", 1)
    };
    let c = member("c", 1);
    let expired = Member {
        expires_at_ms: 20,
        ..member("expired", 1)
    };
    assert_eq!(
        select_routing_members(&[&a, &b, &c, &expired], 20),
        Some(vec![&a, &c])
    );
    assert_eq!(select_routing_members(&[&a, &b, &b], 20), None);
    assert_eq!(select_routing_members(&[&member("", 1)], 21), None);
}

#[test]
fn routing_identity_requires_a_nonempty_value_distinct_from_the_predecessor() {
    let a = member("a", 1);
    let b = member("b", 1);
    assert!(valid_routing_identity(&[&a], 0));
    assert!(valid_routing_identity(&[&a, &b], 1));
    assert!(!valid_routing_identity(&[&member("", 1)], 0));
    assert!(!valid_routing_identity(&[&a, &a], 1));
    assert!(!valid_routing_identity(&[&a, &b], 2));
}

#[test]
fn eligibility_checks_protocol_before_sorting_and_ignores_claim_capacity() {
    let a = member("a", 1);
    let z = member("z", 1);
    let incompatible = Member {
        draining: true,
        ..member("", 2)
    };
    let denied = Membership {
        now_ms: 20,
        members: vec![z.clone(), incompatible, a.clone()],
    };
    assert_eq!(
        eligible_members(&denied),
        Err(OwnershipError::IncompatibleProtocol)
    );
    let invalid = Membership {
        now_ms: 21,
        ..denied
    };
    assert_eq!(
        eligible_members(&invalid),
        Err(OwnershipError::Invalid(
            "invalid or duplicate membership identity".into()
        )),
    );
    let accepted = Membership {
        now_ms: 20,
        members: vec![z.clone(), a.clone()],
    };
    assert_eq!(eligible_members(&accepted), Ok(vec![&a, &z]));
}

#[test]
fn rank_zero_requires_the_first_local_rank() {
    assert!(is_rank_zero(Some(0)));
    assert!(!is_rank_zero(Some(1)));
    assert!(!is_rank_zero(None));
}

#[test]
fn work_scope_carries_the_ranked_member_and_exact_placement_fields() {
    let members = [member("a", 1), member("z", 2)];
    assert!(work_scope(&members, None, &[5], 9).is_none());
    assert!(work_scope(&members, Some(2), &[5], 9).is_none());
    let scope = work_scope(&members, Some(1), &[5, 11], 9).unwrap();
    assert_eq!(
        (
            scope.member_instance_id,
            scope.protocol,
            scope.buckets,
            scope.placement_revision
        ),
        ("z", 2, [5, 11].as_slice(), 9),
    );
}

#[test]
fn takeover_scope_requires_current_protocol_identity_and_bucket() {
    let scope = || WorkScope {
        member_instance_id: "member",
        protocol: PROTOCOL_VERSION,
        buckets: &[2, 4, 9],
        placement_revision: 4,
    };
    assert!(takeover_scope_contains(&scope(), 4));
    assert!(!takeover_scope_contains(&scope(), 3));
    assert!(!takeover_scope_contains(
        &WorkScope {
            member_instance_id: "",
            ..scope()
        },
        4
    ));
    assert!(!takeover_scope_contains(
        &WorkScope {
            protocol: PROTOCOL_VERSION + 1,
            ..scope()
        },
        4
    ));
    let historical = WorkScope {
        buckets: &[4, 2, 9],
        ..scope()
    };
    assert!(!takeover_scope_contains(&historical, 4));
}

#[test]
fn renewal_scope_pins_member_and_revision_when_the_bucket_remains() {
    let scope = WorkScope {
        member_instance_id: "member",
        protocol: PROTOCOL_VERSION,
        buckets: &[2],
        placement_revision: 4,
    };
    assert!(renewal_scope_matches(&scope, "member", 4, 2));
    assert!(!renewal_scope_matches(&scope, "member", 3, 2));
    assert!(!renewal_scope_matches(&scope, "other", 4, 2));
    assert!(!renewal_scope_matches(&scope, "member", 4, 3));
}

#[test]
fn grant_scope_uses_observed_buckets_at_the_pinned_placement() {
    let scope = || WorkScope {
        member_instance_id: "member",
        protocol: 3,
        buckets: &[2],
        placement_revision: 4,
    };
    let empty = WorkScope {
        buckets: &[],
        ..scope()
    };
    assert!(grant_scope_matches(&empty, &scope(), 2));
    assert!(!grant_scope_matches(&scope(), &empty, 2));
    assert!(!grant_scope_matches(
        &scope(),
        &WorkScope {
            protocol: 2,
            ..scope()
        },
        2
    ));
    assert!(!grant_scope_matches(
        &scope(),
        &WorkScope {
            placement_revision: 5,
            ..scope()
        },
        2
    ));
    assert!(!grant_scope_matches(
        &scope(),
        &WorkScope {
            member_instance_id: "other",
            ..scope()
        },
        2
    ));
}
