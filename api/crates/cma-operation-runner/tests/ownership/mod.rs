use cma_operation_runner::ownership::{
    admits_transport_observation, local_renewal, member_blocks_protocol, member_can_claim,
    member_is_live, renewal_admission, renewal_lifetime_ms, renewal_receipt, same_owner,
    LocalRenewal, OwnerIdentity, RenewalAdmission, RenewalReceipt,
};

#[test]
fn receipt_requires_exact_owner_before_deadline() {
    let owner = OwnerIdentity {
        agent_id: "agent-a",
        instance_id: "member-a",
        epoch: 2,
        protocol: 1,
    };
    for changed in [
        OwnerIdentity {
            agent_id: "agent-b",
            ..owner
        },
        OwnerIdentity {
            instance_id: "member-b",
            ..owner
        },
        OwnerIdentity { epoch: 1, ..owner },
        OwnerIdentity {
            protocol: 2,
            ..owner
        },
    ] {
        assert!(!same_owner(owner, changed));
        assert_eq!(
            renewal_receipt(owner, changed, 0),
            RenewalReceipt::WrongOwner
        );
        assert_eq!(
            renewal_receipt(owner, changed, 1),
            RenewalReceipt::WrongOwner
        );
    }
    assert!(same_owner(owner, owner));
    assert_eq!(
        renewal_receipt(owner, owner, -1),
        RenewalReceipt::InvalidDeadline
    );
    assert_eq!(
        renewal_receipt(owner, owner, 0),
        RenewalReceipt::InvalidDeadline
    );
    assert_eq!(renewal_receipt(owner, owner, 1), RenewalReceipt::Accepted);
}

#[test]
fn admission_reuses_only_when_authority_is_current() {
    for retained in [None, Some(false), Some(true)] {
        assert_eq!(renewal_admission(false, retained), RenewalAdmission::Refuse);
    }
    assert_eq!(renewal_admission(true, None), RenewalAdmission::Start);
    assert_eq!(
        renewal_admission(true, Some(false)),
        RenewalAdmission::Reuse
    );
    assert_eq!(
        renewal_admission(true, Some(true)),
        RenewalAdmission::Replace
    );
}

#[test]
fn lifetime_requires_positive_representable_difference() {
    assert_eq!(renewal_lifetime_ms(99, 100), Some(1));
    assert_eq!(renewal_lifetime_ms(100, 100), None);
    assert_eq!(renewal_lifetime_ms(101, 100), None);
    assert_eq!(
        renewal_lifetime_ms(i64::MIN, -1),
        Some(9_223_372_036_854_775_807)
    );
    assert_eq!(renewal_lifetime_ms(i64::MIN, 0), None);
    assert_eq!(renewal_lifetime_ms(i64::MAX, i64::MIN), None);
}

#[test]
fn local_renewal_preserves_terminal_authority() {
    assert_eq!(local_renewal(false, Some(101)), LocalRenewal::Preserve);
    assert_eq!(local_renewal::<u64>(false, None), LocalRenewal::Preserve);
    assert_eq!(
        local_renewal(true, Some(101)),
        LocalRenewal::SetDeadline(101)
    );
    assert_eq!(local_renewal::<u64>(true, None), LocalRenewal::Revoke);
}

#[test]
fn observation_requires_exact_identity_and_room() {
    let received = OwnerIdentity {
        agent_id: "agent",
        instance_id: "manager",
        epoch: 8,
        protocol: 1,
    };
    let prior = OwnerIdentity {
        epoch: 7,
        ..received
    };
    assert!(admits_transport_observation(None, received, 1, 2));
    assert!(admits_transport_observation(Some(received), received, 1, 2));
    assert!(!admits_transport_observation(Some(prior), received, 1, 2));
    assert!(!admits_transport_observation(
        Some(received),
        received,
        2,
        2
    ));
    assert!(!admits_transport_observation(None, received, 2, 2));
}

#[test]
fn member_claim_obeys_store_expiry_and_capacity() {
    assert!(member_is_live(11, 12));
    assert!(!member_is_live(12, 12));
    assert!(member_can_claim(11, 12, false, 1, 1, 4, 5));
    assert!(!member_can_claim(11, 12, false, 1, 1, 5, 5));
    assert!(!member_can_claim(12, 12, false, 1, 1, 4, 5));
    assert!(!member_can_claim(11, 12, true, 1, 1, 4, 5));
    assert!(!member_can_claim(11, 12, false, 2, 1, 4, 5));
}

#[test]
fn protocol_conflict_stops_at_store_expiry() {
    assert!(member_blocks_protocol(11, 12, 2, 1));
    assert!(!member_blocks_protocol(12, 12, 2, 1));
    assert!(!member_blocks_protocol(11, 12, 1, 1));
}
