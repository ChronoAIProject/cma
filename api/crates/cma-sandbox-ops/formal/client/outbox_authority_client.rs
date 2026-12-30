use cma_sandbox_ops::outbox_authority_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_channel_grant_authority_rule() {
    let valid = channel_grant_authority(true, true, true, true);
    assert(valid);
    let different_grant = channel_grant_authority(true, true, false, true);
    assert(!different_grant); // checks channel_grant_authority_rule with outbox_authority_client::check_channel_grant_authority_rule in outbox_authority::channel_grant_authority_rule
}
pub fn check_channel_route_identity_rule() {
    let valid = channel_route_identity(true, true, true, true, true);
    assert(valid);
    let different_binding = channel_route_identity(true, true, true, true, false);
    assert(!different_binding); // checks channel_route_identity_rule with outbox_authority_client::check_channel_route_identity_rule in outbox_authority::channel_route_identity_rule
}
pub fn check_channel_requalify_rule(conflict: bool, prior: u64, observed: u64) {
    let newer = channel_requalify(conflict, prior, observed);
    assert(newer ==> conflict);
    let accepted = channel_requalify(true, 1, 2);
    assert(accepted);
    let repeated = channel_requalify(true, 2, 2);
    assert(!repeated); // checks channel_requalify_rule with outbox_authority_client::check_channel_requalify_rule in outbox_authority::channel_requalify_rule
}
pub fn check_outbox_home_fenced_rule() {
    let retiring = outbox_home_fenced("retiring");
    assert(retiring);
    let open = outbox_home_fenced("active");
    assert(!open); // checks outbox_home_fenced_rule with outbox_authority_client::check_outbox_home_fenced_rule in outbox_authority::outbox_home_fenced_rule
}
pub fn check_outbox_checkpoint_action_rule(matches: Option<(bool, bool)>) {
    let action = outbox_checkpoint_action(matches);
    assert(action is Insert ==> matches.is_none());
    let first = outbox_checkpoint_action(None);
    assert(first is Insert);
    let replay = outbox_checkpoint_action(Some((true, true)));
    assert(replay is RetainObserved);
    let conflict = outbox_checkpoint_action(Some((false, false)));
    assert(conflict is RetainStored); // checks outbox_checkpoint_action_rule with outbox_authority_client::check_outbox_checkpoint_action_rule in outbox_authority::outbox_checkpoint_action_rule
}
}
