use cma_usage::{
    discovery_action, discovery_authority_matches, discovery_issuer_matches, discovery_minute,
    discovery_resume, discovery_start, measured_schedule_cursor, DiscoveryAction, DiscoveryWrite,
};
use vstd::prelude::*;

verus! {

pub fn check_discovery_minute() {
    let rounded = discovery_minute(61);
    assert(rounded == Some(120)); // checks discovery_minute_rule as export_discovery_minute with check_discovery_minute in measured_discovery_keeps_the_authority_and_write_order
    let refused = discovery_minute(u64::MAX);
    assert(refused.is_none());
}

pub fn check_discovery_authority() {
    let accepted = discovery_authority_matches("scope", "issuer", "scope", "issuer", 60);
    assert(accepted);
    let refused = discovery_authority_matches("scope", "issuer", "scope", "issuer", 61);
    assert(!refused); // checks discovery_authority_rule as export_discovery_authority with check_discovery_authority in measured_discovery_keeps_the_authority_and_write_order
}

pub fn check_discovery_issuer() {
    proof { reveal_strlit("owner"); reveal_strlit("other-owner"); }
    let exact = discovery_issuer_matches("owner", "owner");
    assert(exact);
    let mismatch = discovery_issuer_matches("owner", "other-owner");
    assert(!mismatch); // checks discovery_issuer_rule as export_discovery_issuer with check_discovery_issuer in measured_discovery_keeps_the_authority_and_write_order
}

pub fn check_discovery_start() {
    let selected = discovery_start(60, 120);
    assert(selected == 120); // checks discovery_start_rule as export_discovery_start with check_discovery_start in measured_discovery_keeps_the_authority_and_write_order
    let later_authority = discovery_start(180, 120);
    assert(later_authority == 180);
}

pub fn check_discovery_action() {
    let backfill = discovery_action(false, 120, 150);
    assert(backfill matches Some(DiscoveryAction::Create { writes, .. }) && writes@[0] is Stream && writes@[1] is DeliveryIndex); // checks discovery_action_rule as export_discovery_action with check_discovery_action in measured_discovery_keeps_the_authority_and_write_order
    let present = discovery_action(true, 0, u64::MAX);
    assert(present matches Some(DiscoveryAction::Present));
    let overflow = discovery_action(false, 0, u64::MAX);
    assert(overflow.is_none());
}

pub fn check_discovery_resume() {
    let exhausted = discovery_resume(31, Some("previous".to_owned()));
    assert(exhausted.is_none()); // checks discovery_resume_rule as export_discovery_resume with check_discovery_resume in measured_discovery_keeps_the_authority_and_write_order
    let full = discovery_resume(32, Some("previous".to_owned()));
    assert(full matches Some(cursor) && cursor@ == "previous"@);
}

pub fn check_schedule_cursor() {
    let empty = measured_schedule_cursor(&[]);
    assert(empty.is_none());
    let keys = ["first".to_owned(), "last".to_owned()];
    let cursor = measured_schedule_cursor(&keys);
    assert(cursor matches Some(key) && key@ == "last"@); // checks measured_schedule_cursor_rule as export_schedule_cursor with check_schedule_cursor in measured_discovery_keeps_the_authority_and_write_order
}

}
