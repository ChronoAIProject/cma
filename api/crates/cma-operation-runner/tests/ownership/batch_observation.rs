use cma_operation_runner::agent_ownership::{
    batch_observation::{
        batch_observation_plan, member_has_batch_capacity, BatchReadObservation, BatchReadPlan,
    },
    Member, Membership, OwnershipError, PROTOCOL_VERSION,
};

#[test]
fn batch_observation_capacity_uses_exact_member_and_includes_equality() {
    let mut sample = Membership {
        now_ms: 10,
        members: vec![Member {
            instance_id: "local".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: String::new(),
            expires_at_ms: 20,
            draining: false,
            owned_agents: 2,
            max_owned_agents: 2,
        }],
    };
    assert!(member_has_batch_capacity(&sample, "local", 2));
    assert!(!member_has_batch_capacity(&sample, "local", 3));
    assert!(!member_has_batch_capacity(&sample, "local ", 0));
    sample.members.clear();
    assert!(!member_has_batch_capacity(&sample, "local", 0));
}

#[test]
fn batch_observation_preserves_payload_and_refuses_at_cutoff() {
    for span in [i128::MIN, -1, 0] {
        assert_eq!(
            batch_observation_plan(BatchReadObservation::Read {
                leases: [17, 41],
                remaining_ns: span,
            }),
            BatchReadPlan::Contain
        );
    }
    assert_eq!(
        batch_observation_plan(BatchReadObservation::Read {
            leases: [17, 41],
            remaining_ns: 1,
        }),
        BatchReadPlan::Reconcile([17, 41])
    );
    let invalid = OwnershipError::Invalid("invalid observation".into());
    assert_eq!(
        batch_observation_plan::<u8>(BatchReadObservation::StoreError(invalid.clone())),
        BatchReadPlan::Refuse(invalid)
    );
    assert_eq!(
        batch_observation_plan::<u8>(BatchReadObservation::StoreError(
            OwnershipError::Unavailable("read reply lost".into())
        )),
        BatchReadPlan::Contain
    );
    assert_eq!(
        batch_observation_plan::<u8>(BatchReadObservation::TimedOut),
        BatchReadPlan::Contain
    );
}
