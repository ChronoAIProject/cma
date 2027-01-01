use cma_sandbox_ops::outbox_late_mint_patrol_rules::*;
use cma_sandbox_ops::outbox_late_mint_watch_rules::EndedTarget;
use vstd::prelude::*;

verus! {

pub fn check_stored_watch_closed() {
    let absent = stored_watch_closed(None);
    let invalid = stored_watch_closed(Some(None));
    let open = stored_watch_closed(Some(Some(false)));
    let closed = stored_watch_closed(Some(Some(true)));
    assert(absent && !invalid && !open && closed); // checks stored_watch_closed_rule with outbox_late_mint_patrol_client::check_stored_watch_closed in outbox_late_mint_patrol::only_absence_or_a_proved_end_closes_a_watch
}

pub fn check_next_watch_revision() {
    let first = next_watch_revision(None, 0, false, false);
    let next = next_watch_revision(Some(4), 9, true, true);
    let last = next_watch_revision(Some(i64::MAX), 9, true, true);
    let tried = next_watch_revision(None, 1, false, false);
    let claimed = next_watch_revision(None, 0, true, false);
    let stored = next_watch_revision(None, 0, false, true);
    assert(first == NextWatchRevision::Claim(1) && next == NextWatchRevision::Claim(5) && last is Exhausted && tried is Missing && claimed is Missing && stored is Missing); // checks next_watch_revision_rule with outbox_late_mint_patrol_client::check_next_watch_revision in outbox_late_mint_patrol::the_next_claim_counts_one_further
}

pub fn check_watch_ends_revoked() {
    let closed = EndedTarget { closed: true, exhausted: false };
    let open = EndedTarget { closed: false, exhausted: false };
    let all: [EndedTarget; 2] = [closed, closed];
    let one: [EndedTarget; 2] = [closed, open];
    let ends = watch_ends_revoked(1, &all);
    let keyless = watch_ends_revoked(0, &all);
    let waits = watch_ends_revoked(1, &one);
    proof { assert(!one@[1].closed); }
    assert(ends && !keyless && !waits); // checks watch_ends_revoked_rule with outbox_late_mint_patrol_client::check_watch_ends_revoked in outbox_late_mint_patrol::a_revoked_watch_has_a_key_and_no_open_target
}

pub fn check_watch_ends_exhausted() {
    let empty = EmptyTarget { exhausted: true, observed_keys: 0, revoked_keys: 0 };
    let all: [EmptyTarget; 2] = [empty, empty];
    let active: [EmptyTarget; 2] = [empty, EmptyTarget { exhausted: false, ..empty }];
    let observed: [EmptyTarget; 2] = [empty, EmptyTarget { observed_keys: 1, ..empty }];
    let revoked: [EmptyTarget; 2] = [empty, EmptyTarget { revoked_keys: 1, ..empty }];
    let ends = watch_ends_exhausted(&all);
    let waits = watch_ends_exhausted(&active);
    let seen = watch_ends_exhausted(&observed);
    let removed = watch_ends_exhausted(&revoked);
    proof {
        assert(!target_is_empty(active@[1]));
        assert(!target_is_empty(observed@[1]));
        assert(!target_is_empty(revoked@[1]));
    }
    assert(ends && !waits && !seen && !removed); // checks watch_ends_exhausted_rule with outbox_late_mint_patrol_client::check_watch_ends_exhausted in outbox_late_mint_patrol::an_exhausted_watch_records_no_key_at_all
}

pub fn check_open_watches() {
    let closed: [bool; 3] = [false, true, false];
    let open = open_watches(&closed);
    proof { reveal_with_fuel(open_places, 4); }
    assert(open@.map_values(|place: usize| place as int) =~= seq![0int, 2int]); // checks open_watches_rule with outbox_late_mint_patrol_client::check_open_watches in outbox_late_mint_patrol::every_open_watch_holds_the_erasure_in_order
}

}
