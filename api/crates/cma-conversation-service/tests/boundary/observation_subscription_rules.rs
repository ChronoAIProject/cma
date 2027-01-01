use cma_conversation_service::observation_subscription_rules::*;

#[test]
fn observation_scope_requires_the_exact_live_incarnation() {
    use SubscriptionScope::{Allowed, InspectIncarnation, Refused};

    for (live, agent, requested, expected) in [
        (Some(true), "agent-a", None, InspectIncarnation),
        (Some(true), "agent-a", Some(Some("first")), Allowed),
        (Some(true), "agent-b", None, Refused),
        (Some(true), "agent-a", Some(Some("second")), Refused),
        (Some(true), "agent-a", Some(None), Refused),
        (Some(false), "agent-a", None, Refused),
        (None, "agent-a", None, Refused),
    ] {
        assert_eq!(
            observation_subscription_scope(live, "agent-a", "first", agent, requested),
            expected,
        );
    }
}

#[test]
fn observation_slot_applies_both_caps_and_preserves_the_successor() {
    use SubscriptionSlot::{Allocated, InspectLane, Refused};

    assert_eq!(observation_subscription_slot(1023, None, u64::MAX), InspectLane);
    assert_eq!(observation_subscription_slot(1024, None, 4), Refused);
    assert_eq!(observation_subscription_slot(1023, Some((true, 256)), 9), Allocated(10));
    assert_eq!(observation_subscription_slot(1023, Some((false, 255)), 41), Allocated(42));
    assert_eq!(observation_subscription_slot(1023, Some((false, 256)), 9), Refused);
    assert_eq!(observation_subscription_slot(0, Some((true, 1)), u64::MAX), Refused);
}

#[test]
fn observation_notice_errors_end_subscriptions_before_custody_checks() {
    use SubscriptionCurrent::{Current, Ended, InspectCustody};
    assert_eq!(observation_subscription_current(true, None), Ended);
    assert_eq!(observation_subscription_current(false, None), InspectCustody);
    assert_eq!(observation_subscription_current(false, Some(false)), Current);
    assert_eq!(observation_subscription_current(false, Some(true)), Ended);
    assert_eq!(observation_subscription_current(true, Some(false)), Ended);
}

#[test]
fn observation_custody_checks_lease_then_store_then_unavailable_notice() {
    use SubscriptionCustody::{Held, InspectNotice, InspectStore, Lost};
    assert_eq!(observation_subscription_custody(false, None, None), Lost);
    assert_eq!(observation_subscription_custody(true, None, None), InspectStore);
    assert_eq!(observation_subscription_custody(true, Some(false), None), Lost);
    assert_eq!(observation_subscription_custody(true, Some(true), None), InspectNotice);
    assert_eq!(observation_subscription_custody(true, Some(true), Some(true)), Lost);
    assert_eq!(observation_subscription_custody(true, Some(true), Some(false)), Held);
}

#[test]
fn observation_routed_agent_keeps_the_exact_live_scope() {
    let id = String::from("agent");
    assert!(std::ptr::eq(observation_routed_agent(true, &id).unwrap(), &id));
    assert!(observation_routed_agent(false, &id).is_none());
}

#[test]
fn observation_notice_reaches_only_the_current_subscription_and_preserves_result() {
    use ObservationNotice::{Deliver, Ended, Inspect};
    assert!(matches!(observation_notice::<u64, u8>(false, Some(Some(Ok(13)))), Ended));
    assert!(matches!(observation_notice::<u64, u8>(true, None), Inspect));
    assert!(matches!(observation_notice::<u64, u8>(true, Some(None)), Ended));
    assert!(matches!(observation_notice::<u64, u8>(true, Some(Some(Ok(99)))), Deliver(Ok(99))));
    assert!(matches!(observation_notice::<u64, u8>(true, Some(Some(Err(31)))), Deliver(Err(31))));
}
