use cma_sandbox_ops::outbox_late_mint_state::LateMintTargetStatus;
use cma_sandbox_ops::outbox_late_mint_watch_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_new_watch_times() {
    let started = new_watch_times(1, 1000, 10, 100);
    let empty = new_watch_times(0, 1000, 10, 100);
    let still = new_watch_times(1, 1000, 0, 100);
    let short = new_watch_times(1, 1000, 10, 9);
    let late = new_watch_times(1, i64::MAX, 10, 10);
    assert(started == Some(WatchTimes { next_patrol_at_ms: 1010, expires_at_ms: 1100 }) && empty is None && still is None && short is None && late == Some(WatchTimes { next_patrol_at_ms: i64::MAX, expires_at_ms: i64::MAX })); // checks new_watch_times_rule with outbox_late_mint_watch_client::check_new_watch_times in outbox_late_mint_watch::a_watch_starts_with_a_target_and_an_ordered_horizon
}

pub fn check_watch_has_targets() {
    let none = watch_has_targets(0);
    let one = watch_has_targets(1);
    assert(!none && one); // checks watch_has_targets_rule with outbox_late_mint_watch_client::check_watch_has_targets in outbox_late_mint_watch::a_stored_watch_names_a_target
}

pub fn check_watch_is_active(other: &str)
    requires other@ != "active"@,
{
    let active = watch_is_active("active");
    let ended = watch_is_active(other);
    assert(active && !ended); // checks watch_is_active_rule with outbox_late_mint_watch_client::check_watch_is_active in outbox_late_mint_watch::only_an_active_watch_is_patrolled
}

pub fn check_watch_revision() {
    let first = watch_revision(0, None, false);
    let third = watch_revision(2, Some(3), true);
    let zero = watch_revision(0, Some(0), false);
    let tried = watch_revision(1, None, false);
    let held = watch_revision(0, None, true);
    assert(first == WatchRevision::Unclaimed && third == WatchRevision::Claimed(3) && zero == WatchRevision::Malformed && tried == WatchRevision::Missing && held == WatchRevision::Missing); // checks watch_revision_rule with outbox_late_mint_watch_client::check_watch_revision in outbox_late_mint_watch::a_revision_is_missing_only_before_the_first_claim
}

pub fn check_watch_claim_lease() {
    let none = watch_claim_lease(0);
    let some = watch_claim_lease(1);
    assert(!none && some); // checks watch_claim_lease_rule with outbox_late_mint_watch_client::check_watch_claim_lease in outbox_late_mint_watch::a_claim_ends_above_zero
}

pub fn check_revoked_keys_agree(one: &str, two: &str)
    requires one@ != two@,
{
    let both = [one, two];
    let turned = [two, one];
    let first = [one];
    let same = revoked_keys_agree(&turned, &both);
    let lost = revoked_keys_agree(&first, &both);
    let extra = revoked_keys_agree(&both, &first);
    let none = revoked_keys_agree(&[], &[]);
    assert(both@[0]@ == one@ && both@[1]@ == two@ && turned@[0]@ == two@ && turned@[1]@ == one@ && first@[0]@ == one@);
    assert(!key_is_in(first@, both@[1]));
    assert(same && !lost && !extra && !none); // checks revoked_keys_agree_rule with outbox_late_mint_watch_client::check_revoked_keys_agree in outbox_late_mint_watch::the_revoked_keys_are_exactly_those_of_the_targets
}

pub fn check_target_was_exhausted() {
    let exhausted = target_was_exhausted(LateMintTargetStatus::Exhausted);
    let revoked = target_was_exhausted(LateMintTargetStatus::Revoked);
    let active = target_was_exhausted(LateMintTargetStatus::Active);
    assert(exhausted && !revoked && !active); // checks target_was_exhausted_rule with outbox_late_mint_watch_client::check_target_was_exhausted in outbox_late_mint_watch::only_exhaustion_requires_the_horizon
}

pub fn check_stored_watch_end(label: &str)
    requires label@ != "exhausted"@, label@ != "revoked"@,
{
    let exhausted = stored_watch_end("exhausted");
    let revoked = stored_watch_end("revoked");
    let active = stored_watch_end("active");
    let unknown = stored_watch_end(label);
    assert(exhausted is Exhausted && revoked is Revoked && active is Unknown && unknown is Unknown); // checks stored_watch_end_rule with outbox_late_mint_watch_client::check_stored_watch_end in outbox_late_mint_watch::only_a_stored_end_selects_its_evidence
}

pub fn check_any_target_exhausted() {
    let done = EndedTarget { closed: true, exhausted: true };
    let revoked = EndedTarget { closed: true, exhausted: false };
    let mixed = [revoked, done];
    let single = [revoked];
    let some = any_target_exhausted(&mixed);
    let none = any_target_exhausted(&single);
    assert(mixed@[1] == done && single@[0] == revoked);
    assert(some && !none); // checks any_target_exhausted_rule with outbox_late_mint_watch_client::check_any_target_exhausted in outbox_late_mint_watch::one_exhausted_target_is_found_anywhere
}

pub fn check_closed_watch() {
    let done = EndedTarget { closed: true, exhausted: true };
    let revoked = EndedTarget { closed: true, exhausted: false };
    let open = EndedTarget { closed: false, exhausted: false };
    let all = [done, done];
    let mixed = [revoked, done];
    let part = [done, open];
    let watch = EndedWatch { claimed: false, created_at_ms: 1, expires_at_ms: 9, targets: &all, end: WatchEnd::Exhausted { at_ms: 9 } };
    let exhausted = closed_watch(watch);
    let held = closed_watch(EndedWatch { claimed: true, ..watch });
    let early = closed_watch(EndedWatch { end: WatchEnd::Exhausted { at_ms: 8 }, ..watch });
    let unfinished = closed_watch(EndedWatch { targets: &part, ..watch });
    let other = closed_watch(EndedWatch { targets: &mixed, ..watch });
    let late = closed_watch(EndedWatch { targets: &mixed, end: WatchEnd::Revoked { in_time: true, same_keys: true }, ..watch });
    let soon = closed_watch(EndedWatch { targets: &mixed, end: WatchEnd::Revoked { in_time: false, same_keys: true }, ..watch });
    let strange = closed_watch(EndedWatch { targets: &mixed, end: WatchEnd::Revoked { in_time: true, same_keys: false }, ..watch });
    assert(all@[0] == done && all@[1] == done && mixed@[0] == revoked && mixed@[1] == done && part@[1] == open);
    assert(exhausted && !held && !early && !unfinished && !other && late && !soon && !strange); // checks closed_watch_rule with outbox_late_mint_watch_client::check_closed_watch in outbox_late_mint_watch::a_watch_closes_only_with_its_complete_evidence
}

}
