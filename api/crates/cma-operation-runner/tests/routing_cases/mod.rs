use cma_operation_runner::routing::{
    eligible_members, is_rank_zero, membership_publication, select_routing_members,
    valid_routing_identity, work_scope, Publication,
};
use cma_sandbox_domain::ownership::{Member, Membership, OwnershipError};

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
