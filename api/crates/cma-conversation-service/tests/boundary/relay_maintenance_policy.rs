use cma_conversation_service::relay_maintenance_policy::{
    maintenance_resume_current_owner, maintenance_sample_progress,
};
use cma_conversation_service::{
    relay_diagnostics::Refusal,
    relay_maintenance_policy::{
        maintenance_claim_invitation, maintenance_draining_member, maintenance_draining_owner, maintenance_member_index, maintenance_exchange,
        maintenance_invitation_reply, maintenance_lease_live, maintenance_member_progress,
        maintenance_missing_agent, maintenance_reply_capacity, maintenance_reply_owner,
        maintenance_request_capacity, maintenance_resume_owner, maintenance_runtime_matches,
        maintenance_settings_resolution, maintenance_wait_refusal, MaintenanceExchange,
        SettingsOwnerResolution,
    },
};

#[test]
fn keeps_the_exact_membership_sample_boundary() {
    assert!(maintenance_lease_live(41, 40));
    assert!(!maintenance_lease_live(41, 41));
    assert!(!maintenance_lease_live(41, 42));
    assert!(maintenance_lease_live(-1, -2));
}

#[test]
fn only_owner_missing_may_resume_a_newly_observed_owner() {
    assert!(maintenance_resume_owner(Refusal::OwnerMissing));
    assert!(!maintenance_resume_owner(Refusal::OwnerMemberUnavailable));
    assert!(!maintenance_resume_owner(Refusal::MembershipUnavailable));
}

#[test]
fn only_epoch_zero_invites_a_claim() {
    assert!(maintenance_claim_invitation(0));
    assert!(!maintenance_claim_invitation(1));
    assert!(!maintenance_claim_invitation(u64::MAX));
}

#[test]
fn rereads_owner_after_either_original_invitation_reply() {
    assert!(maintenance_invitation_reply(204));
    assert!(maintenance_invitation_reply(503));
    assert!(!maintenance_invitation_reply(200));
    assert!(!maintenance_invitation_reply(409));
}

#[test]
fn requires_the_retained_runtime_handle() {
    assert!(maintenance_runtime_matches(Some("runtime-a"), "runtime-a"));
    assert!(!maintenance_runtime_matches(Some("runtime-b"), "runtime-a"));
    assert!(!maintenance_runtime_matches(None, "runtime-a"));
}

#[test]
fn keeps_invitation_scope_and_exact_established_owner() {
    let current = ("agt-a", "member-a", 5, 1);
    let invitation = ("agt-a", "member-a", 0, 1);
    assert!(maintenance_reply_owner(
        "agt-a", "member-a", current, current
    ));
    assert!(maintenance_reply_owner(
        "agt-a", "member-a", invitation, current
    ));
    assert!(!maintenance_reply_owner(
        "agt-b", "member-a", invitation, current
    ));
    assert!(!maintenance_reply_owner(
        "agt-a", "member-b", invitation, current
    ));
    assert!(!maintenance_reply_owner(
        "agt-a",
        "member-a",
        current,
        ("agt-a", "member-a", 6, 1)
    ));
    assert!(!maintenance_reply_owner(
        "agt-a",
        "member-a",
        current,
        ("agt-a", "member-a", 5, 2)
    ));
}

#[test]
fn requires_a_departure_or_strictly_fewer_owned_agents() {
    assert!(maintenance_member_progress(5, None));
    assert!(maintenance_member_progress(5, Some(4)));
    assert!(!maintenance_member_progress(5, Some(5)));
    assert!(!maintenance_member_progress(5, Some(6)));
}

#[test]
fn retains_both_timeout_refusals() {
    assert_eq!(
        maintenance_wait_refusal(true),
        Refusal::OwnerMemberUnavailable
    );
    assert_eq!(maintenance_wait_refusal(false), Refusal::OwnerMissing);
}

#[test]
fn retains_the_saturating_reply_allowance() {
    let limit = 16 * 1024 * 1024;
    assert!(maintenance_reply_capacity(limit, limit - 2, 2));
    assert!(!maintenance_reply_capacity(limit, limit - 2, 3));
    assert!(maintenance_reply_capacity(limit, limit + 1, 0));
    assert!(!maintenance_reply_capacity(limit, limit + 1, 1));
}

#[test]
fn accepts_the_exact_serialized_request_ceiling() {
    let limit = 2 * 1024 * 1024;
    assert!(maintenance_request_capacity(limit, limit));
    assert!(!maintenance_request_capacity(limit, limit + 1));
}

#[test]
fn keeps_the_destination_and_the_exact_nonmissing_refusal() {
    assert_eq!(
        maintenance_settings_resolution(Ok("same owner")),
        SettingsOwnerResolution::Destination("same owner")
    );
    assert_eq!(
        maintenance_settings_resolution::<&str>(Err(Refusal::OwnerMissing)),
        SettingsOwnerResolution::Missing
    );
    assert_eq!(
        maintenance_settings_resolution::<&str>(Err(Refusal::OwnerMemberUnavailable)),
        SettingsOwnerResolution::Refuse(Refusal::OwnerMemberUnavailable)
    );
}

#[test]
fn refuses_missing_agent_with_durable_owner_history() {
    assert!(maintenance_missing_agent(false));
    assert!(!maintenance_missing_agent(true));
}

#[test]
fn keeps_the_original_exchange_result_or_timeout() {
    assert_eq!(
        maintenance_exchange::<_, &str, ()>(Ok(Ok("same reply"))),
        MaintenanceExchange::Reply("same reply")
    );
    assert_eq!(
        maintenance_exchange::<&str, _, ()>(Ok(Err((
            "native failure",
            Refusal::ControlBindingUnavailable
        )))),
        MaintenanceExchange::Refusal("native failure", Refusal::ControlBindingUnavailable)
    );
    assert_eq!(
        maintenance_exchange::<&str, &str, ()>(Err(())),
        MaintenanceExchange::Deadline
    );
}

#[test]
fn waits_only_for_a_live_draining_member() {
    assert!(maintenance_draining_member(true, 41, 40));
    assert!(!maintenance_draining_member(true, 41, 41));
    assert!(!maintenance_draining_member(true, 41, 42));
    assert!(!maintenance_draining_member(false, 41, 40));
}


#[test]
fn only_missing_owner_checks_readiness() {
    assert!(!maintenance_resume_current_owner(Refusal::OwnerMemberUnavailable, || {
        panic!("other refusal must not check coordinator readiness")
    }));
    assert!(!maintenance_resume_current_owner(Refusal::OwnerMissing, || false));
    assert!(maintenance_resume_current_owner(Refusal::OwnerMissing, || true));
}

#[test]
fn current_sample_precedes_the_original_drain_progress_check() {
    assert!(!maintenance_sample_progress(false, Some(5), || panic!("stale sample")));
    assert!(maintenance_sample_progress(true, None, || panic!("no draining member")));
    assert!(!maintenance_sample_progress(true, Some(5), || Some(5)));
    assert!(maintenance_sample_progress(true, Some(5), || Some(4)));
    assert!(maintenance_sample_progress(true, Some(5), || None));
}

#[test]
fn the_first_identity_match_wins_even_if_a_later_member_is_live() {
    let multiple = maintenance_member_index("replica", &[("other", 31, true), ("replica", 17, false), ("replica", 29, true)]);
    let missing = maintenance_member_index("replica", &[("other", 31, true)]);
    let empty = maintenance_member_index("replica", &[]);
    assert!(multiple == Some(1) && missing == None && empty == None);
}

#[test]
fn a_later_duplicate_cannot_turn_a_non_draining_or_expired_owner_into_a_wait() {
    let active = maintenance_draining_owner("replica", 17, &[("replica", 29, false), ("replica", 31, true)]);
    let expired = maintenance_draining_owner("replica", 17, &[("replica", 17, true), ("replica", 31, true)]);
    let first = maintenance_draining_owner("replica", 17, &[("other", 31, true), ("replica", 19, true), ("replica", 31, true)]);
    let missing = maintenance_draining_owner("replica", 17, &[("other", 31, true)]);
    assert!(active == None && expired == None && first == Some(1) && missing == None);
}
