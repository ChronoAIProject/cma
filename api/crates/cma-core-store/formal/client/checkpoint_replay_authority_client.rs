use cma_core_store::checkpoint_replay_authority::rules::*;
use vstd::prelude::*;

verus! {

fn check_record_of_update(update: &str, other: &str)
    requires update@ != other@,
{
    let same = record_of_update(Some(update), update);
    let foreign = record_of_update(Some(other), update);
    let absent = record_of_update(None, update);
    assert(same && !foreign && !absent); // checks record_of_update_rule with check_record_of_update in checkpoint_replay_authority::only_the_lease_of_the_same_update_is_taken
}

fn check_lease_to_record() {
    let repeated = lease_to_record(Some(4u64), Some(5u64));
    let settled = lease_to_record(Some(4u64), None);
    let first = lease_to_record(None, Some(5u64));
    let free = lease_to_record(None::<u64>, None);
    assert(repeated == Some(4u64) && settled == Some(4u64) && first == Some(5u64) && free is None); // checks lease_to_record_rule with check_lease_to_record in checkpoint_replay_authority::a_first_record_takes_the_lease_of_the_row
}

fn check_replay_lease() {
    let same = replay_lease_holds(Some(true), CurrentLease::Other, 4, true);
    let changed = replay_lease_holds(Some(false), CurrentLease::Settled(4), 4, false);
    let free = replay_lease_holds(None, CurrentLease::Absent, 0, false);
    let used = replay_lease_holds(None, CurrentLease::Absent, 4, false);
    let leased = replay_lease_holds(None, CurrentLease::Absent, 0, true);
    let settled = replay_lease_holds(None, CurrentLease::Settled(4), 4, false);
    let later = replay_lease_holds(None, CurrentLease::Settled(5), 4, false);
    let zero = replay_lease_holds(None, CurrentLease::Settled(0), 0, false);
    let running = replay_lease_holds(None, CurrentLease::Other, 4, false);
    assert(same && !changed && free && !used && !leased && settled && !later && !zero && !running); // checks replay_lease_rule with check_replay_lease in checkpoint_replay_authority::a_repeat_needs_the_lease_of_its_first_write
}

fn check_replayed_agent(same: SameAgent) {
    let unchanged = replayed_agent_unchanged(same);
    let created = same.id && same.created_at && same.creation_key && same.creation_fingerprint;
    let state = same.next_fence && same.status && same.stop_reason;
    let turn = same.conversation && same.generation && same.turn_timeout && same.active_turn;
    assert(unchanged == (created && state && turn)); // checks replayed_agent_rule with check_replayed_agent in checkpoint_replay_authority::a_repeat_needs_the_same_agent
}

fn check_replayable_status() {
    let live = replayable_status(true, false, false);
    let failed = replayable_status(false, true, false);
    let full = replayable_status(false, true, true);
    let stopped = replayable_status(false, false, true);
    assert(live && !failed && full && !stopped); // checks replayable_status_rule with check_replayable_status in checkpoint_replay_authority::a_failed_agent_answers_only_for_a_full_log
}

fn check_replay_position() {
    let open = replay_position_holds(ReplayPosition { stored: true, repaired: None, closes_turn: false, timeout_blocks: false, after: 4, last: 5 });
    let held = replay_position_holds(ReplayPosition { stored: true, repaired: None, closes_turn: false, timeout_blocks: true, after: 4, last: 5 });
    let repaired = replay_position_holds(ReplayPosition { stored: false, repaired: Some(true), closes_turn: false, timeout_blocks: false, after: 4, last: 5 });
    let moved = replay_position_holds(ReplayPosition { stored: false, repaired: Some(false), closes_turn: false, timeout_blocks: false, after: 4, last: 5 });
    let elsewhere = replay_position_holds(ReplayPosition { stored: false, repaired: None, closes_turn: true, timeout_blocks: false, after: 5, last: 5 });
    let closed = replay_position_holds(ReplayPosition { stored: true, repaired: None, closes_turn: true, timeout_blocks: true, after: 5, last: 5 });
    let early = replay_position_holds(ReplayPosition { stored: true, repaired: None, closes_turn: true, timeout_blocks: false, after: 4, last: 5 });
    assert(open && !held && repaired && !moved && !elsewhere && closed && !early); // checks replay_position_rule with check_replay_position in checkpoint_replay_authority::a_repeat_stands_where_the_agent_is
}

fn check_checkpoint_answer(same: SameCheckpoint)
    requires same.update,
{
    let absent = checkpoint_answer(None);
    let other = checkpoint_answer(Some(SameCheckpoint { update: false, fingerprint: true, conversation: true, generation: true, active_turn: true, output: true, outcome: true }));
    let recorded = checkpoint_answer(Some(same));
    let content = same.fingerprint && same.conversation && same.generation && same.active_turn && same.output && same.outcome;
    assert(absent is New && other is New && (if content { recorded is Recorded } else { recorded is Conflict })); // checks checkpoint_answer_rule with check_checkpoint_answer in checkpoint_replay_authority::only_the_same_content_answers_an_update
}

fn check_anchor_reached() {
    let free = anchor_reached(false, None, 4);
    let same = anchor_reached(true, Some(4), 4);
    let later = anchor_reached(true, Some(5), 4);
    let earlier = anchor_reached(true, Some(3), 4);
    let absent = anchor_reached(true, None, 4);
    assert(free && same && later && !earlier && !absent); // checks anchor_reached_rule with check_anchor_reached in checkpoint_replay_authority::a_repair_waits_for_its_position
}

fn check_checkpoint_read_on() {
    let whole = checkpoint_read_on(false, false);
    let same = checkpoint_read_on(true, true);
    let other = checkpoint_read_on(true, false);
    assert(whole && same && !other); // checks checkpoint_read_on_rule with check_checkpoint_read_on in checkpoint_replay_authority::only_the_same_checkpoint_is_read_in_segments
}

}
