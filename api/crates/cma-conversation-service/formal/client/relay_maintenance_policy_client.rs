use cma_conversation_service::{
    relay_diagnostics::Refusal,
    relay_maintenance_policy::{
        maintenance_claim_invitation, maintenance_draining_member, maintenance_draining_owner, maintenance_member_index, maintenance_invitation_reply, maintenance_lease_live,
        maintenance_member_progress, maintenance_reply_capacity, maintenance_reply_owner,
        maintenance_request_capacity, maintenance_resume_owner, maintenance_runtime_matches,
        maintenance_wait_refusal, maintenance_exchange, maintenance_missing_agent,
        maintenance_settings_resolution, MaintenanceExchange, SettingsOwnerResolution,
    },
};
use cma_conversation_service::relay_maintenance_policy::{
    maintenance_resume_current_owner, maintenance_sample_progress,
};
use cma_conversation_service::relay_maintenance_policy::{
    maintenance_ready_one_answer,
    maintenance_resume_current_owner_rule,
    maintenance_sample_one_answer,
    maintenance_sample_progress_rule,
    maintenance_observation_answers_once,
};
use vstd::prelude::*;

verus! {

proof fn disclose_relay_maintenance_policy_answer<T, R: FnOnce() -> T>(read: R, answer: T)
    requires
        read.requires(()),
        read.ensures((), answer),
        forall |other: T| #[trigger] read.ensures((), other) ==> other == answer,
    ensures maintenance_observation_answers_once(read),
{
    assert forall |first: T, second: T|
        #[trigger] read.ensures((), first) && #[trigger] read.ensures((), second)
        implies first == second by {}
}

pub fn check_maintenance_lease_live() {
    let live = maintenance_lease_live(41, 40);
    let expired = maintenance_lease_live(41, 41);
    let past = maintenance_lease_live(41, 42);
    assert(live && !expired && !past); // checks maintenance_lease_live_rule with relay_maintenance_policy_client::check_maintenance_lease_live in relay_maintenance_policy::keeps_the_exact_membership_sample_boundary
}

pub fn check_maintenance_resume_owner() {
    let can_resume = maintenance_resume_owner(Refusal::OwnerMissing);
    let unavailable = maintenance_resume_owner(Refusal::OwnerMemberUnavailable);
    assert(can_resume && !unavailable); // checks maintenance_resume_owner_rule with relay_maintenance_policy_client::check_maintenance_resume_owner in relay_maintenance_policy::only_owner_missing_may_resume_a_newly_observed_owner
}

pub fn check_maintenance_claim_invitation() {
    let invitation = maintenance_claim_invitation(0);
    let active = maintenance_claim_invitation(1);
    assert(invitation && !active); // checks maintenance_claim_invitation_rule with relay_maintenance_policy_client::check_maintenance_claim_invitation in relay_maintenance_policy::only_epoch_zero_invites_a_claim
}

pub fn check_maintenance_invitation_reply() {
    let acknowledgment = maintenance_invitation_reply(204);
    let unavailable = maintenance_invitation_reply(503);
    let conflicting = maintenance_invitation_reply(409);
    assert(acknowledgment && unavailable && !conflicting); // checks maintenance_invitation_reply_rule with relay_maintenance_policy_client::check_maintenance_invitation_reply in relay_maintenance_policy::rereads_owner_after_either_original_invitation_reply
}

pub fn check_maintenance_runtime_matches() {
    proof { reveal_strlit("run-a"); reveal_strlit("run-b"); }
    let exact = maintenance_runtime_matches(Some("run-a"), "run-a");
    let foreign = maintenance_runtime_matches(Some("run-b"), "run-a");
    let absent = maintenance_runtime_matches(None, "run-a");
    assert(exact && !foreign && !absent); // checks maintenance_runtime_matches_rule with relay_maintenance_policy_client::check_maintenance_runtime_matches in relay_maintenance_policy::requires_the_retained_runtime_handle
}

pub fn check_maintenance_reply_owner() {
    proof {
        reveal_strlit("agt-a");
        reveal_strlit("agt-b");
        reveal_strlit("member-a");
        reveal_strlit("member-b");
    }
    let active = ("agt-a", "member-a", 5u64, 1u32);
    let invitation = ("agt-a", "member-a", 0u64, 1u32);
    let current = maintenance_reply_owner("agt-a", "member-a", active, active);
    let claimed = maintenance_reply_owner("agt-a", "member-a", invitation, active);
    let wrong_agent = maintenance_reply_owner("agt-a", "member-a", invitation, ("agt-b", "member-a", 5u64, 1u32));
    let wrong_member = maintenance_reply_owner("agt-a", "member-a", invitation, ("agt-a", "member-b", 5u64, 1u32));
    let other_epoch = maintenance_reply_owner("agt-a", "member-a", active, ("agt-a", "member-a", 6u64, 1u32));
    let other_protocol = maintenance_reply_owner("agt-a", "member-a", active, ("agt-a", "member-a", 5u64, 2u32));
    assert(current && claimed && !wrong_agent && !wrong_member && !other_epoch && !other_protocol); // checks maintenance_reply_owner_rule with relay_maintenance_policy_client::check_maintenance_reply_owner in relay_maintenance_policy::keeps_invitation_scope_and_exact_established_owner
}

pub fn check_maintenance_member_progress() {
    let left = maintenance_member_progress(5, None);
    let decreased = maintenance_member_progress(5, Some(4));
    let equal = maintenance_member_progress(5, Some(5));
    assert(left && decreased && !equal); // checks maintenance_member_progress_rule with relay_maintenance_policy_client::check_maintenance_member_progress in relay_maintenance_policy::requires_a_departure_or_strictly_fewer_owned_agents
}

pub fn check_maintenance_wait_refusal() {
    let draining = maintenance_wait_refusal(true);
    let no_owner = maintenance_wait_refusal(false);
    assert(draining is OwnerMemberUnavailable && no_owner is OwnerMissing); // checks maintenance_wait_refusal_rule with relay_maintenance_policy_client::check_maintenance_wait_refusal in relay_maintenance_policy::retains_both_timeout_refusals
}

pub fn check_maintenance_reply_capacity() {
    let exact = maintenance_reply_capacity(32, 30, 2);
    let over = maintenance_reply_capacity(32, 30, 3);
    let already_over_empty = maintenance_reply_capacity(32, 40, 0);
    let already_over_nonempty = maintenance_reply_capacity(32, 40, 1);
    assert(exact && !over && already_over_empty && !already_over_nonempty); // checks maintenance_reply_capacity_rule with relay_maintenance_policy_client::check_maintenance_reply_capacity in relay_maintenance_policy::retains_the_saturating_reply_allowance
}

pub fn check_maintenance_request_capacity() {
    let exact = maintenance_request_capacity(4096, 4096);
    let over = maintenance_request_capacity(4096, 4097);
    assert(exact && !over); // checks maintenance_request_capacity_rule with relay_maintenance_policy_client::check_maintenance_request_capacity in relay_maintenance_policy::accepts_the_exact_serialized_request_ceiling
}

pub fn check_maintenance_settings_resolution(original: u64) {
    let preserved = maintenance_settings_resolution(Ok(original));
    let missing = maintenance_settings_resolution::<u64>(Err(Refusal::OwnerMissing));
    let unavailable = maintenance_settings_resolution::<u64>(Err(Refusal::OwnerMemberUnavailable));
    assert(preserved == SettingsOwnerResolution::Destination(original) && missing is Missing && unavailable == SettingsOwnerResolution::Refuse(Refusal::OwnerMemberUnavailable)); // checks maintenance_settings_resolution_rule with relay_maintenance_policy_client::check_maintenance_settings_resolution in relay_maintenance_policy::keeps_the_destination_and_the_exact_nonmissing_refusal
}

pub fn check_maintenance_missing_agent() {
    let prepared = maintenance_missing_agent(false);
    let earlier_owned = maintenance_missing_agent(true);
    assert(prepared && !earlier_owned); // checks maintenance_missing_agent_rule with relay_maintenance_policy_client::check_maintenance_missing_agent in relay_maintenance_policy::refuses_missing_agent_with_durable_owner_history
}

pub fn check_maintenance_exchange(response: u64, native_error: u32) {
    let success = maintenance_exchange::<_, u32, ()>(Ok(Ok(response)));
    let failure = maintenance_exchange::<u64, _, ()>(Ok(Err((native_error, Refusal::ControlBindingUnavailable))));
    let delayed = maintenance_exchange::<u64, u32, ()>(Err(()));
    assert(success == MaintenanceExchange::Reply(response) && failure == MaintenanceExchange::Refusal(native_error, Refusal::ControlBindingUnavailable) && delayed is Deadline); // checks maintenance_exchange_rule with relay_maintenance_policy_client::check_maintenance_exchange in relay_maintenance_policy::keeps_the_original_exchange_result_or_timeout
}

pub fn check_maintenance_draining_member() {
    let pending = maintenance_draining_member(true, 41, 40);
    let expired = maintenance_draining_member(true, 41, 41);
    let ordinary = maintenance_draining_member(false, 41, 40);
    assert(pending && !expired && !ordinary); // checks maintenance_draining_member_rule with relay_maintenance_policy_client::check_maintenance_draining_member in relay_maintenance_policy::waits_only_for_a_live_draining_member
}


pub fn check_maintenance_resume_current_owner() {
    let check = || -> (ready: bool) requires false { true };
    let other = maintenance_resume_current_owner(Refusal::OwnerMemberUnavailable, check);
    let check = || -> (ready: bool) ensures !ready { false };
    proof { disclose_relay_maintenance_policy_answer(check, false); }
    let unavailable = maintenance_resume_current_owner(Refusal::OwnerMissing, check);
    let check = || -> (ready: bool) ensures ready { true };
    proof { disclose_relay_maintenance_policy_answer(check, true); }
    let ready = maintenance_resume_current_owner(Refusal::OwnerMissing, check);
    assert(!unavailable); // checks maintenance_resume_current_owner_rule with relay_maintenance_policy_client::check_maintenance_resume_current_owner in relay_maintenance_policy::only_missing_owner_checks_readiness
    assert(!other && ready);
}

pub fn check_maintenance_sample_progress() {
    let lookup = || -> (members: Option<u32>) requires false { Some(1) };
    let stale = maintenance_sample_progress(false, Some(5), lookup);
    let lookup = || -> (members: Option<u32>) requires false { Some(1) };
    let current_without_drain = maintenance_sample_progress(true, None, lookup);
    let lookup = || -> (members: Option<u32>) ensures members == Some(5u32) { Some(5) };
    proof { disclose_relay_maintenance_policy_answer(lookup, Some(5u32)); }
    let equal = maintenance_sample_progress(true, Some(5), lookup);
    let lookup = || -> (members: Option<u32>) ensures members == Some(4u32) { Some(4) };
    proof { disclose_relay_maintenance_policy_answer(lookup, Some(4u32)); }
    let decreased = maintenance_sample_progress(true, Some(5), lookup);
    assert(!equal); // checks maintenance_sample_progress_rule with relay_maintenance_policy_client::check_maintenance_sample_progress in relay_maintenance_policy::current_sample_precedes_the_original_drain_progress_check
    assert(!stale && current_without_drain && decreased);
}


proof fn maintenance_resume_current_owner_has_one_result<R: FnOnce() -> bool>(
    previous: Refusal, read: R, first: bool, second: bool,
)
    requires
        maintenance_ready_one_answer(previous, read),
        maintenance_resume_current_owner_rule(previous, read, first),
        maintenance_resume_current_owner_rule(previous, read, second),
    ensures first == second,
{
}

proof fn maintenance_sample_progress_has_one_result<R: FnOnce() -> Option<u32>>(
    current: bool, draining: Option<u32>, read: R, first: bool, second: bool,
)
    requires
        maintenance_sample_one_answer(current, draining, read),
        maintenance_sample_progress_rule(current, draining, read, first),
        maintenance_sample_progress_rule(current, draining, read, second),
    ensures first == second,
{
}
pub fn the_first_identity_match_wins_even_if_a_later_member_is_live() {
    let multiple = maintenance_member_index("replica", &[("other", 31, true), ("replica", 17, false), ("replica", 29, true)]);
    let missing = maintenance_member_index("replica", &[("other", 31, true)]);
    let empty = maintenance_member_index("replica", &[]);
    proof { reveal_strlit("replica"); reveal_strlit("other"); }
    assert(multiple == Some(1) && missing == None && empty == None); // checks maintenance_member_index_rule with the_first_identity_match_wins_even_if_a_later_member_is_live in relay_maintenance_policy::the_first_identity_match_wins_even_if_a_later_member_is_live
}

pub fn a_later_duplicate_cannot_turn_a_non_draining_or_expired_owner_into_a_wait() {
    let active = maintenance_draining_owner("replica", 17, &[("replica", 29, false), ("replica", 31, true)]);
    let expired = maintenance_draining_owner("replica", 17, &[("replica", 17, true), ("replica", 31, true)]);
    let first = maintenance_draining_owner("replica", 17, &[("other", 31, true), ("replica", 19, true), ("replica", 31, true)]);
    let missing = maintenance_draining_owner("replica", 17, &[("other", 31, true)]);
    proof { reveal_strlit("replica"); reveal_strlit("other"); }
    assert(active == None && expired == None && first == Some(1) && missing == None); // checks maintenance_draining_owner_rule with a_later_duplicate_cannot_turn_a_non_draining_or_expired_owner_into_a_wait in relay_maintenance_policy::a_later_duplicate_cannot_turn_a_non_draining_or_expired_owner_into_a_wait
}

}
