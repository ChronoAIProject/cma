use cma_sandbox_ops::outbox_finality_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_pool_claim_uid_finality_rule() {
    let exact = pool_claim_uid_finality(Some("uid"), Some("uid"));
    assert(exact is Confirmed);
    let bare = pool_claim_uid_finality(None, None);
    assert(bare is RequireSendFinality);
    let other = pool_claim_uid_finality(Some("uid"), Some("other"));
    assert(other is Mismatch); // checks pool_claim_uid_finality_rule with outbox_finality_client::check_pool_claim_uid_finality_rule in outbox_finality::pool_claim_uid_finality_rule
}
pub fn check_pool_send_finality_rule(executing: bool, refused: bool, post: bool) {
    let result = pool_send_finality(executing, refused, post);
    assert(result is CheckUnsentJournal ==> !post && !executing);
    let ended = pool_send_finality(false, true, true);
    assert(ended is Confirmed);
    let executing = pool_send_finality(true, true, true);
    assert(executing is Defer); // checks pool_send_finality_rule with outbox_finality_client::check_pool_send_finality_rule in outbox_finality::pool_send_finality_rule
}
pub fn check_watch_target_evidence_rule(status: WatchTarget, observed: usize, revoked: usize) {
    let result = watch_target_evidence(status, observed, revoked);
    assert(result is Closed ==> observed == 0);
    let revoked = watch_target_evidence(WatchTarget::Revoked, 0, 1);
    assert(revoked is Closed);
    let missing = watch_target_evidence(WatchTarget::Revoked, 0, 0);
    assert(missing is MissingRevokedKeys); // checks watch_target_evidence_rule with outbox_finality_client::check_watch_target_evidence_rule in outbox_finality::watch_target_evidence_rule
}
pub fn check_revoked_watch_time_rule() {
    let exact = revoked_watch_time(1, 10, 10, true);
    assert(exact);
    let too_early = revoked_watch_time(1, 10, 9, true);
    assert(!too_early); // checks revoked_watch_time_rule with outbox_finality_client::check_revoked_watch_time_rule in outbox_finality::revoked_watch_time_rule
}
pub fn check_debt_reference_retirement_rule() {
    let prior = debt_reference_retirement(1, 2, false);
    assert(prior);
    let foreign = debt_reference_retirement(2, 2, false);
    assert(!foreign); // checks debt_reference_retirement_rule with outbox_finality_client::check_debt_reference_retirement_rule in outbox_finality::debt_reference_retirement_rule
}
pub fn check_debt_retry_floor_rule(due: i64, floor: i64) {
    let result = debt_retry_floor(due, floor);
    assert(result >= due && result >= floor);
    let already_due = debt_retry_floor(10, 5);
    assert(already_due == 10);
    let clamped = debt_retry_floor(5, 10);
    assert(clamped == 10); // checks debt_retry_floor_rule with outbox_finality_client::check_debt_retry_floor_rule in outbox_finality::debt_retry_floor_rule
}
pub fn check_home_debt_origin_rule(origin: (&str, &str, &str), debt: (&str, &str, &str)) {
    let matches = home_debt_origin(origin, debt);
    let original = ("sandbox", "owner", "home-debt");
    let exact = home_debt_origin(original, original);
    let foreign_sandbox = home_debt_origin(original, ("other", "owner", "home-debt"));
    let foreign_owner = home_debt_origin(original, ("sandbox", "other", "home-debt"));
    let foreign_key = home_debt_origin(original, ("sandbox", "owner", "other"));
    let ghost same = origin.0@ == debt.0@ && origin.1@ == debt.1@ && origin.2@ == debt.2@;
    assert((matches <==> same) && exact && !foreign_sandbox && !foreign_owner && !foreign_key); // checks home_debt_origin_rule with outbox_finality_client::check_home_debt_origin_rule in outbox_finality::home_debt_origin_rule
}
pub fn check_home_dispatch_route_rule() {
    let original = home_dispatch_route(2, 2, false);
    assert(original is FailedCreate);
    let retained = home_dispatch_route(1, 2, true);
    assert(retained is Retirement);
    let ungrouped = home_dispatch_route(1, 2, false);
    assert(ungrouped is Invalid); // checks home_dispatch_route_rule with outbox_finality_client::check_home_dispatch_route_rule in outbox_finality::home_dispatch_route_rule
}
}
