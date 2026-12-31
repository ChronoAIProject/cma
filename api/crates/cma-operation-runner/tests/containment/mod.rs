use cma_operation_runner::agent_ownership::RetirementIntent;
use cma_operation_runner::containment::{
    retain_retirement_timer, retirement_start, RetirementStart,
};

#[test]
fn retirement_releases_displacement_only_for_cooperative_admission() {
    assert_eq!(
        retirement_start(true, RetirementIntent::Inactive),
        RetirementStart::Inactive
    );
    assert_eq!(
        retirement_start(true, RetirementIntent::Cooperative),
        RetirementStart::ReleaseDisplacedThenCooperate
    );
    for intent in [RetirementIntent::Inactive, RetirementIntent::Cooperative] {
        assert_eq!(retirement_start(false, intent), RetirementStart::Keep);
    }
}

#[test]
fn timer_retention_uses_the_entire_owner_identity() {
    use cma_operation_runner::ownership::OwnerIdentity;

    let owner = OwnerIdentity {
        agent_id: "agent",
        instance_id: "manager",
        epoch: 9,
        protocol: 1,
    };
    let foreign = [
        OwnerIdentity {
            agent_id: "other",
            ..owner
        },
        OwnerIdentity {
            instance_id: "replacement",
            ..owner
        },
        OwnerIdentity { epoch: 10, ..owner },
        OwnerIdentity {
            protocol: 2,
            ..owner
        },
    ];

    assert!(!retain_retirement_timer(owner, &[]));
    assert!(!retain_retirement_timer(owner, &foreign));
    assert!(retain_retirement_timer(
        owner,
        &[foreign[0], owner, foreign[2]]
    ));
}
