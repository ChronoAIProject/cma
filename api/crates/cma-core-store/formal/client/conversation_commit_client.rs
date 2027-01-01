use cma_core_store::agent_log_segments::conversation::checkpoint::rules::Authority;
use cma_core_store::conversation_commit::rules::*;
use vstd::prelude::*;

verus! {

fn check_queue_open() {
    let free = queue_open(None);
    let waits = queue_open(Some(1));
    assert(free && waits);
    let now = queue_open(Some(0));
    let late = queue_open(Some(-1));
    assert(!now && !late); // checks queue_open_rule with check_queue_open in conversation_commit::a_write_ends_with_its_queue
}

fn check_names_unpublished() {
    let named = names_unpublished(true, true);
    assert(named);
    let refused = names_unpublished(true, false);
    let conversation = names_unpublished(false, true);
    assert(!refused && !conversation); // checks names_unpublished_rule with check_names_unpublished in conversation_commit::each_end_has_its_answer
}

fn check_checkpoint_adopts(guard: u8, proof: u16) {
    let live = checkpoint_adopts(&Authority::<u8, u16>::Live, true);
    assert(live);
    let quiet = checkpoint_adopts(&Authority::<u8, u16>::Live, false);
    let reopens = checkpoint_adopts(&Authority::<u8, u16>::Reopen(guard), true);
    let settles = checkpoint_adopts(&Authority::<u8, u16>::Capacity(proof), true);
    assert(!quiet && !reopens && !settles); // checks checkpoint_adopts_rule with check_checkpoint_adopts in conversation_commit::only_the_live_recorder_adopts_segments
}

fn check_fenced_after() {
    let quiet = fenced_after(false);
    assert(quiet);
    let published = fenced_after(true);
    assert(!published); // checks fenced_after_rule with check_fenced_after in conversation_commit::a_quiet_checkpoint_is_fenced_after_its_step
}

fn check_answer_needs_proof() {
    let agent = answer_needs_proof(true, false);
    let owned = answer_needs_proof(false, true);
    assert(agent && owned);
    let free = answer_needs_proof(false, false);
    assert(!free); // checks answer_needs_proof_rule with check_answer_needs_proof in conversation_commit::an_answer_without_an_owner_needs_no_proof
}

fn check_starts_setup() {
    let turn = SetupTurn { onboarding: true, setup: true, first: Some(3), active: Some(3), starts: true };
    let named = starts_setup(turn);
    assert(named);
    let later = starts_setup(SetupTurn { onboarding: true, setup: true, first: Some(3), active: Some(4), starts: true });
    let other = starts_setup(SetupTurn { onboarding: true, setup: false, first: Some(3), active: Some(3), starts: true });
    let plain = starts_setup(SetupTurn { onboarding: false, setup: true, first: Some(3), active: Some(3), starts: true });
    let idle = starts_setup(SetupTurn { onboarding: true, setup: true, first: None, active: None, starts: true });
    assert(!later && !other && !plain && !idle); // checks setup_turn_rule with check_starts_setup in conversation_commit::a_setup_is_named_only_in_its_first_turn
}

fn check_counted_retry() {
    let opening = counted_retry(FailedAt::Opening, true);
    let writing = counted_retry(FailedAt::Writing, true);
    let commit = counted_retry(FailedAt::Commit, true);
    assert(opening == Some(CountedRetry::Unavailable) && writing == Some(CountedRetry::Conflict));
    let refused = counted_retry(FailedAt::Refused, false);
    assert(commit == Some(CountedRetry::Conflict) && refused is None); // checks counted_retry_rule with check_counted_retry in conversation_commit::only_an_attempt_that_goes_on_is_counted
}

fn check_first_turn_end() {
    let entries = [TurnEntry::Other, TurnEntry::Interrupted, TurnEntry::Completed];
    let first = first_turn_end(&entries);
    let failed = first_turn_end(&[TurnEntry::Failed]);
    let quiet = first_turn_end(&[TurnEntry::Other]);
    assert(entries@[0] is Other && entries@[1] is Interrupted);
    assert(first == Some(1usize) && failed == Some(0usize) && quiet is None); // checks first_turn_end_rule with check_first_turn_end in conversation_commit::only_the_first_end_of_a_turn_is_announced
}

fn check_settles_smaller() {
    let full = settles_smaller(SettlementEnd::Full);
    let stored = settles_smaller(SettlementEnd::Stored);
    let refused = settles_smaller(SettlementEnd::Refused);
    assert(full && !stored && !refused); // checks settles_smaller_rule with check_settles_smaller in conversation_commit::a_full_log_takes_the_next_smaller_settlement
}

}
