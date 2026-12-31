use cma_core_store::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_capacity_recovery::carrier_replace::{
        recovery_carrier_can_replace, recovery_carrier_replaces, CarrierPosition,
    },
};

#[test]
fn replace_needs_the_exact_successor_and_new_agent_revision() {
    let previous = CarrierPosition {
        work_revision: 2,
        agent_revision: 11,
        through_sequence: 40,
    };
    let next = CarrierPosition {
        work_revision: 3,
        agent_revision: 12,
        through_sequence: 40,
    };
    assert!(recovery_carrier_can_replace(previous, next));
    assert!(recovery_carrier_can_replace(
        previous,
        CarrierPosition {
            through_sequence: 41,
            ..next
        }
    ));
    for invalid in [
        CarrierPosition {
            work_revision: 4,
            ..next
        },
        CarrierPosition {
            agent_revision: 11,
            ..next
        },
        CarrierPosition {
            through_sequence: 39,
            ..next
        },
    ] {
        assert!(!recovery_carrier_can_replace(previous, invalid));
    }
    assert!(!recovery_carrier_can_replace(
        CarrierPosition {
            work_revision: u64::MAX,
            ..previous
        },
        CarrierPosition {
            work_revision: 0,
            ..next
        },
    ));
    assert!(exactly_one_match(1));
    assert!(!exactly_one_match(0));
    assert!(!exactly_one_match(2));
}

#[test]
fn a_replacement_needs_the_same_request_and_target() {
    let previous = CarrierPosition {
        work_revision: 2,
        agent_revision: 11,
        through_sequence: 40,
    };
    let next = CarrierPosition {
        work_revision: 3,
        agent_revision: 12,
        through_sequence: 41,
    };
    for (same_request, same_target, accepted) in [
        (true, true, true),
        (true, false, false),
        (false, true, false),
        (false, false, false),
    ] {
        assert_eq!(
            recovery_carrier_replaces(same_request, same_target, previous, next),
            accepted
        );
        assert!(!recovery_carrier_replaces(
            same_request,
            same_target,
            next,
            previous
        ));
    }
}
