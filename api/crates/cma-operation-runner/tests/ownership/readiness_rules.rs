use cma_operation_runner::agent_ownership::coordinator_lifecycle::Lifecycle;
use cma_operation_runner::agent_ownership::readiness_rules::{
    agent_is_untracked, claim_may_be_tracked, deadline_is_ahead, earliest_end, grant_may_read_view,
    grant_view, heartbeat_answer, heartbeat_refused_as, legacy_heartbeat_step,
    lifecycle_publication, lifecycle_reply, local_lease_ended_first, maintenance_has_ended,
    membership_has_expired, planned_stop_is_live, prompt_may_wait, renewal_member,
    routing_has_changed, sample_age_ms, view_publication, GrantView, LegacyHeartbeatStep,
    LifecyclePublication, LifecycleReply, ViewPublication,
};
use cma_operation_runner::agent_ownership::{HeartbeatError, OwnershipError};
use cma_operation_runner::ownership::RenewalMemberState;

#[test]
fn a_planned_stop_counts_only_before_expiry() {
    assert!(planned_stop_is_live(true, false, false, 1));
    assert!(!planned_stop_is_live(true, false, false, 0));
    assert!(!planned_stop_is_live(false, false, false, 1));
    assert!(!planned_stop_is_live(true, true, false, 1));
    assert!(!planned_stop_is_live(true, false, true, 1));
}

#[test]
fn only_a_registered_member_expires() {
    assert!(membership_has_expired(Some(0)));
    assert!(membership_has_expired(Some(-1)));
    assert!(!membership_has_expired(Some(1)));
    assert!(!membership_has_expired(None));
}

#[test]
fn a_prompt_waits_only_on_a_live_view_without_a_slot() {
    assert!(prompt_may_wait(true, true, false, Some(1)));
    assert!(!prompt_may_wait(false, true, false, Some(1)));
    assert!(!prompt_may_wait(true, false, false, Some(1)));
    assert!(!prompt_may_wait(true, true, true, Some(1)));
    assert!(!prompt_may_wait(true, true, false, Some(0)));
    assert!(!prompt_may_wait(true, true, false, None));
}

#[test]
fn a_sample_age_stops_at_the_largest_value() {
    assert_eq!(sample_age_ms(0), 0);
    assert_eq!(sample_age_ms(i64::MAX as u128), i64::MAX);
    assert_eq!(sample_age_ms(i64::MAX as u128 + 1), i64::MAX);
    assert_eq!(sample_age_ms(u128::MAX), i64::MAX);
}

#[test]
fn only_a_known_deadline_is_ahead() {
    assert!(deadline_is_ahead(Some(1)));
    assert!(!deadline_is_ahead(Some(0)));
    assert!(!deadline_is_ahead(None));
}

#[test]
fn a_member_renews_its_owners_only_while_it_serves() {
    use RenewalMemberState::{Draining, Serving, Unavailable};
    for (failed, remaining, draining, contained, obsolete, state) in [
        (true, 1, false, false, false, Unavailable),
        (false, 0, true, false, true, Unavailable),
        (false, 1, false, true, true, Serving { obsolete: true }),
        (false, 1, false, false, false, Serving { obsolete: false }),
        (
            false,
            1,
            true,
            false,
            true,
            Draining {
                planned_legacy_stop: true,
                obsolete: true,
            },
        ),
        (
            false,
            1,
            true,
            true,
            false,
            Draining {
                planned_legacy_stop: false,
                obsolete: false,
            },
        ),
    ] {
        assert_eq!(
            renewal_member(failed, remaining, draining, contained, obsolete),
            state
        );
    }
}

#[test]
fn a_timeout_is_charged_to_the_lease_that_ended_first() {
    let deadline = HeartbeatError::Deadline;
    let refused = HeartbeatError::Store(OwnershipError::Stale);
    assert!(local_lease_ended_first(1, 0, Some(&deadline)));
    assert!(!local_lease_ended_first(0, 0, Some(&deadline)));
    assert!(!local_lease_ended_first(1, 1, Some(&deadline)));
    assert!(!local_lease_ended_first(1, 0, Some(&refused)));
    assert!(!local_lease_ended_first(1, 0, None));
}

#[test]
fn a_heartbeat_extends_only_a_running_member() {
    use LegacyHeartbeatStep::{Extend, Refuse, Stop};
    for (draining, contained, failed, remaining, step) in [
        (false, false, false, 1, Extend),
        (false, true, false, 1, Extend),
        (true, false, false, 1, Stop),
        (true, true, false, 1, Refuse),
        (true, false, true, 1, Refuse),
        (false, false, true, 1, Refuse),
        (false, false, false, 0, Refuse),
        (true, false, false, 0, Refuse),
    ] {
        assert_eq!(
            legacy_heartbeat_step(draining, contained, failed, remaining),
            step
        );
    }
}

#[test]
fn a_drain_checks_a_sample_without_publishing_it() {
    assert_eq!(view_publication(1, false), ViewPublication::Suppress);
    assert_eq!(view_publication(0, false), ViewPublication::Publish);
    assert_eq!(view_publication(-1, false), ViewPublication::Publish);
    assert_eq!(view_publication(1, true), ViewPublication::CheckOnly);
    assert_eq!(view_publication(0, true), ViewPublication::CheckOnly);
}

#[test]
fn a_view_ends_with_the_first_lease() {
    assert_eq!(earliest_end(&[]), None);
    assert_eq!(earliest_end(&[7]), Some(0));
    assert_eq!(earliest_end(&[5, 3, 3]), Some(1));
    assert_eq!(earliest_end(&[3, 5, -1]), Some(2));
}

#[test]
fn routing_changes_only_with_other_eligible_members() {
    assert!(!routing_has_changed(true, Some(&["a", "b"]), &["a", "b"]));
    assert!(routing_has_changed(true, Some(&["a", "b"]), &["a", "c"]));
    assert!(routing_has_changed(true, Some(&["a"]), &["a", "b"]));
    assert!(routing_has_changed(true, Some(&["a", "b"]), &["a"]));
    assert!(routing_has_changed(true, None, &[]));
    assert!(!routing_has_changed(false, None, &["a"]));
    assert!(!routing_has_changed(false, Some(&["a"]), &["b"]));
}

#[test]
fn a_grant_reuses_only_a_view_beyond_its_minimum() {
    assert_eq!(grant_view(true, Some(2), 1), GrantView::Reuse);
    assert_eq!(grant_view(true, Some(1), 1), GrantView::Refresh);
    assert_eq!(grant_view(true, None, 0), GrantView::Refresh);
    assert_eq!(grant_view(false, Some(2), 1), GrantView::Refuse);
}

#[test]
fn a_skipped_member_renewal_ends_the_grant() {
    assert!(grant_may_read_view(None));
    assert!(grant_may_read_view(Some(true)));
    assert!(!grant_may_read_view(Some(false)));
}

#[test]
fn only_the_serving_owner_tracks_a_claim() {
    assert!(claim_may_be_tracked("member-a", "member-a", true));
    assert!(!claim_may_be_tracked("member-b", "member-a", true));
    assert!(!claim_may_be_tracked("member-a", "member-a", false));
}

#[test]
fn a_reply_names_a_submitted_claim_once() {
    assert_eq!(lifecycle_reply(true, false), LifecycleReply::First);
    assert_eq!(lifecycle_reply(true, true), LifecycleReply::Repeated);
    assert_eq!(lifecycle_reply(false, false), LifecycleReply::Unsubmitted);
    assert_eq!(lifecycle_reply(false, true), LifecycleReply::Unsubmitted);
}

#[test]
fn a_missing_reply_withdraws_only_the_captured_claim() {
    use LifecyclePublication::{Confirm, Keep, Withdraw};
    for (same_registration, same_claim, replied, publication) in [
        (true, true, true, Confirm),
        (true, true, false, Withdraw),
        (true, false, true, Keep),
        (true, false, false, Keep),
        (false, true, true, Keep),
        (false, true, false, Keep),
    ] {
        assert_eq!(
            lifecycle_publication(same_registration, same_claim, replied),
            publication
        );
    }
}

#[test]
fn a_drain_and_a_failure_end_the_maintenance() {
    assert!(!maintenance_has_ended(Lifecycle::Serving));
    assert!(maintenance_has_ended(Lifecycle::Draining));
    assert!(maintenance_has_ended(Lifecycle::Failed));
}

#[test]
fn an_occupied_slot_is_never_untracked() {
    assert!(agent_is_untracked("agent-a", None));
    assert!(!agent_is_untracked("agent-a", Some("agent-a")));
    assert!(agent_is_untracked("agent-a", Some("agent-b")));
}

#[test]
fn a_heartbeat_without_an_answer_passed_its_deadline() {
    let stale = HeartbeatError::Store(OwnershipError::Stale);
    assert_eq!(heartbeat_answer(Some(Ok(7))), Ok(7));
    assert_eq!(heartbeat_answer::<u8>(Some(Err(stale.clone()))), Err(stale));
    assert_eq!(heartbeat_answer::<u8>(None), Err(HeartbeatError::Deadline));
}

#[test]
fn a_passed_deadline_is_an_unavailable_store() {
    let message = || String::from("the deadline has passed");
    assert_eq!(
        heartbeat_refused_as(HeartbeatError::Deadline, message()),
        OwnershipError::Unavailable(message())
    );
    for error in [
        OwnershipError::Stale,
        OwnershipError::IncompatibleProtocol,
        OwnershipError::Unavailable("offline".into()),
    ] {
        let refused = HeartbeatError::Store(error.clone());
        assert_eq!(heartbeat_refused_as(refused, message()), error);
    }
}
