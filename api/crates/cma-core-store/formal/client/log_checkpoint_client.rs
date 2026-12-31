use cma_core_store::agent_log_segments::conversation::checkpoint::rules::*;
use cma_core_store::agent_log_segments::conversation::rules::Source;
use vstd::prelude::*;

verus! {

pub fn each_authority_has_its_own_plan() {
    let live = authority_plan(&Authority::<u8, u8>::Live);
    let stale = authority_plan(&Authority::<u8, u8>::StaleTurn);
    let policy = authority_plan(&Authority::<u8, u8>::TurnPolicy);
    let reopen = authority_plan(&Authority::<u8, u8>::Reopen(1u8));
    let capacity = authority_plan(&Authority::<u8, u8>::Capacity(1u8));
    assert(live.replays && live.settles_commands && !live.writes_after && !stale.replays && stale.settles_commands && !policy.replays && !policy.settles_commands && !policy.writes_after && !reopen.replays && reopen.writes_after && capacity.replays && capacity.writes_after && !capacity.settles_commands); // checks checkpoint_authority_rule as log-checkpoint-authority with log_checkpoint_client::each_authority_has_its_own_plan in agent_log_checkpoint::each_authority_has_its_own_plan
}

pub fn only_the_live_recorder_lends_its_row() {
    let live = authority_source(&Authority::<u8, u8>::Live, 7u8);
    let stale = authority_source(&Authority::<u8, u8>::StaleTurn, 7u8);
    let policy = authority_source(&Authority::<u8, u8>::TurnPolicy, 7u8);
    let reopen = authority_source(&Authority::<u8, u8>::Reopen(1u8), 7u8);
    let capacity = authority_source(&Authority::<u8, u8>::Capacity(1u8), 7u8);
    assert(live == Source::Live(7u8) && stale is StaleTurn && policy is TurnPolicy && reopen is Checkpoint && capacity is Checkpoint); // checks checkpoint_source_rule as log-checkpoint-source with log_checkpoint_client::only_the_live_recorder_lends_its_row in agent_log_checkpoint::only_the_live_recorder_lends_its_row
}

pub fn a_checkpoint_needs_the_present_runtime() {
    let agent = CurrentAgent { same: true, restarting: false, superseded: false };
    let same = checkpoint_open(true, CurrentAgent { restarting: true, ..agent });
    let changed = checkpoint_open(true, CurrentAgent { same: false, ..agent });
    let ordinary = checkpoint_open(false, CurrentAgent { same: false, ..agent });
    let restarting = checkpoint_open(false, CurrentAgent { restarting: true, ..agent });
    let superseded = checkpoint_open(false, CurrentAgent { superseded: true, ..agent });
    assert(same && !changed && ordinary && !restarting && !superseded); // checks checkpoint_open_rule as log-checkpoint-open with log_checkpoint_client::a_checkpoint_needs_the_present_runtime in agent_log_checkpoint::a_checkpoint_needs_the_present_runtime
}

pub fn only_a_quiet_checkpoint_moves_its_anchor() {
    let moved = reanchors(false, true);
    let other = reanchors(false, false);
    let mutated = reanchors(true, true);
    assert(moved && !other && !mutated); // checks checkpoint_reanchor_rule as log-checkpoint-reanchor with log_checkpoint_client::only_a_quiet_checkpoint_moves_its_anchor in agent_log_checkpoint::only_a_quiet_checkpoint_moves_its_anchor
}

pub fn a_checkpoint_follows_what_was_read() {
    let same = checkpoint_unchanged(true, true, true);
    let agent = checkpoint_unchanged(false, true, true);
    let checkpoint = checkpoint_unchanged(true, false, true);
    let ended = checkpoint_unchanged(true, true, false);
    assert(same && !agent && !checkpoint && !ended); // checks checkpoint_unchanged_rule as log-checkpoint-unchanged with log_checkpoint_client::a_checkpoint_follows_what_was_read in agent_log_checkpoint::a_checkpoint_follows_what_was_read
}

pub fn a_quiet_checkpoint_changes_no_log() {
    let quiet = CheckpointedWork { mutation: None, matches: true, appends: false, closes_turn: false };
    let still = describes_work(quiet);
    let appends = describes_work(CheckpointedWork { appends: true, ..quiet });
    let closes = describes_work(CheckpointedWork { closes_turn: true, ..quiet });
    let stored = describes_work(CheckpointedWork { mutation: Some(true), appends: true, closes_turn: true, ..quiet });
    let foreign = describes_work(CheckpointedWork { mutation: Some(false), ..quiet });
    let other = describes_work(CheckpointedWork { matches: false, ..quiet });
    assert(still && !appends && !closes && stored && !foreign && !other); // checks checkpoint_work_rule as log-checkpoint-work with log_checkpoint_client::a_quiet_checkpoint_changes_no_log in agent_log_checkpoint::a_quiet_checkpoint_changes_no_log
}

pub fn a_checkpoint_is_written_once() {
    let quiet = checkpoint_write(false, true);
    let after = checkpoint_write(true, true);
    let installed = checkpoint_write(true, false);
    assert(quiet is OnReadRow && after is AfterPublication && installed is Installed); // checks checkpoint_write_rule as log-checkpoint-write with log_checkpoint_client::a_checkpoint_is_written_once in agent_log_checkpoint::a_checkpoint_is_written_once
}

pub fn a_turn_is_settled_once() {
    let stale = settles_once(&Authority::<u8, u8>::StaleTurn, true);
    let again = settles_once(&Authority::<u8, u8>::StaleTurn, false);
    let policy = settles_once(&Authority::<u8, u8>::TurnPolicy, false);
    let live = settles_once(&Authority::<u8, u8>::Live, false);
    assert(stale && !again && !policy && live); // checks checkpoint_once_rule as log-checkpoint-once with log_checkpoint_client::a_turn_is_settled_once in agent_log_checkpoint::a_turn_is_settled_once
}

}
