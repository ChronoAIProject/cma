use cma_operation_runner::agent_ownership::{
    acquire_rules::{
        acquisition_needs_a_serving_member, acquisition_wait, agent_turn, fresh_acquisition,
        grant_publication, late_grant_is_published, retained_owner, slot_refusal, start_refusal,
        wait_allows_readback, waiter_goes_on, AcquisitionWait, AgentTurn, FreshAcquisition,
        GrantPublication, RetainedOwner,
    },
    OwnershipError,
};
use cma_operation_runner::ownership::OwnerIdentity;

fn unavailable() -> OwnershipError {
    OwnershipError::Unavailable("store".into())
}

#[test]
fn only_a_serving_member_acquires() {
    assert_eq!(acquisition_needs_a_serving_member(true), Ok(()));
    assert_eq!(
        acquisition_needs_a_serving_member(false),
        Err(OwnershipError::Stale)
    );
}

#[test]
fn a_busy_agent_is_waited_for_only_on_request() {
    assert_eq!(agent_turn(true, false), AgentTurn::Taken);
    assert_eq!(agent_turn(true, true), AgentTurn::Taken);
    assert_eq!(agent_turn(false, true), AgentTurn::Wait);
    assert_eq!(agent_turn(false, false), AgentTurn::Refuse);
}

#[test]
fn a_waiter_stops_only_after_a_found_end() {
    assert!(waiter_goes_on(None));
    assert!(waiter_goes_on(Some(true)));
    assert!(!waiter_goes_on(Some(false)));
}

#[test]
fn only_a_retiring_owner_is_replaced() {
    for retiring in [None, Some(false), Some(true)] {
        assert_eq!(retained_owner(true, retiring), RetainedOwner::Reuse);
    }
    assert_eq!(retained_owner(false, Some(true)), RetainedOwner::Replace);
    assert_eq!(retained_owner(false, Some(false)), RetainedOwner::Refuse);
    assert_eq!(retained_owner(false, None), RetainedOwner::Refuse);
}

#[test]
fn the_deferral_is_asked_for_last() {
    use FreshAcquisition::{AskDeferral, Leave, Refuse, Start};
    for deferred in [None, Some(false), Some(true)] {
        assert_eq!(fresh_acquisition(true, 1, false, deferred), Leave);
        assert_eq!(
            fresh_acquisition(false, 1, false, deferred),
            Refuse("heartbeat_skipped")
        );
        assert_eq!(
            fresh_acquisition(false, 0, false, deferred),
            Refuse("receiver_not_quiescent")
        );
    }
    assert_eq!(fresh_acquisition(false, 0, true, None), AskDeferral);
    assert_eq!(
        fresh_acquisition(false, 0, true, Some(true)),
        Refuse("receiver_cleanup_deferred")
    );
    assert_eq!(fresh_acquisition(false, 0, true, Some(false)), Start);
}

#[test]
fn the_earliest_refusal_names_the_reason() {
    assert_eq!(start_refusal(1, false, false, false, 0), None);
    for (facts, reason) in [
        ((0, true, true, true, 1), "member_deadline"),
        ((-1, false, false, false, 0), "member_deadline"),
        ((1, true, true, true, 1), "coordinator_draining"),
        ((1, false, true, true, 1), "coordinator_failed"),
        ((1, false, false, true, 1), "dependency_hold"),
        ((1, false, false, false, 1), "heartbeat_skipped"),
    ] {
        let (member_ns, draining, failed, held, skipped) = facts;
        assert_eq!(
            start_refusal(member_ns, draining, failed, held, skipped),
            Some(reason)
        );
    }
}

#[test]
fn a_new_agent_needs_a_free_place() {
    assert_eq!(slot_refusal(Some(true), true, 2, 1), None);
    assert_eq!(
        slot_refusal(Some(false), true, 0, 1),
        Some("retained_slot_changed")
    );
    assert_eq!(slot_refusal(None, true, 2, 1), None);
    assert_eq!(slot_refusal(None, false, 0, 1), None);
    assert_eq!(slot_refusal(None, false, 1, 1), Some("owner_capacity"));
    assert_eq!(slot_refusal(None, false, 0, 0), Some("owner_capacity"));
}

#[test]
fn only_a_contained_outage_keeps_the_write() {
    for contained in [false, true] {
        assert_eq!(
            acquisition_wait(Ok(7), contained),
            AcquisitionWait::Settled(7)
        );
        assert_eq!(
            acquisition_wait::<u8>(Err(OwnershipError::Stale), contained),
            AcquisitionWait::Refuse(OwnershipError::Stale)
        );
    }
    assert_eq!(
        acquisition_wait::<u8>(Err(unavailable()), true),
        AcquisitionWait::Keep
    );
    assert_eq!(
        acquisition_wait::<u8>(Err(unavailable()), false),
        AcquisitionWait::Refuse(unavailable())
    );
}

#[test]
fn only_the_first_wait_allows_a_readback() {
    assert!(wait_allows_readback(true, false));
    assert!(!wait_allows_readback(true, true));
    assert!(!wait_allows_readback(false, false));
    assert!(!wait_allows_readback(false, true));
}

#[test]
fn a_later_request_publishes_only_its_exact_owner() {
    use GrantPublication::{Publish, ReadBack, Withhold};
    let own = OwnerIdentity {
        agent_id: "agent",
        instance_id: "member",
        epoch: 2,
        protocol: 1,
    };
    for held in [false, true] {
        assert_eq!(grant_publication(true, None, None, held), Publish);
        assert_eq!(
            grant_publication(false, Some(own), Some(own), held),
            Publish
        );
        assert_eq!(grant_publication(false, Some(own), None, held), Withhold);
        for other in [
            OwnerIdentity { epoch: 1, ..own },
            OwnerIdentity { protocol: 2, ..own },
            OwnerIdentity {
                agent_id: "other",
                ..own
            },
            OwnerIdentity {
                instance_id: "other",
                ..own
            },
        ] {
            assert_eq!(
                grant_publication(false, Some(other), Some(own), held),
                Withhold
            );
        }
    }
    assert_eq!(grant_publication(false, None, Some(own), false), ReadBack);
    assert_eq!(grant_publication(false, None, Some(own), true), Withhold);
}

#[test]
fn only_a_confirmed_late_grant_without_an_owner_is_published() {
    assert!(late_grant_is_published(true, false, true));
    assert!(!late_grant_is_published(false, false, true));
    assert!(!late_grant_is_published(true, true, true));
    assert!(!late_grant_is_published(true, false, false));
}
