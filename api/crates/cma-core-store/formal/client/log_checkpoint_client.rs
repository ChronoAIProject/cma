use cma_core_store::agent_log_segments::conversation::checkpoint::rules::*;
use cma_core_store::agent_log_segments::conversation::rules::Source;
use cma_core_store::compared::rules::Compared;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

fn same(left: &u8, right: &u8) -> (same: bool)
    ensures same == (*left == *right),
{
    *left == *right
}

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
    let exact = checkpoint_open(true, CurrentAgent { agent: Compared { actual: &1u8, expected: &1u8, equal: same }, status: AgentStatus::Restarting, stored_generation: Some(9), generation: None });
    let changed = checkpoint_open(true, CurrentAgent { agent: Compared { actual: &2u8, expected: &1u8, equal: same }, status: AgentStatus::Ready, stored_generation: None, generation: None });
    let ordinary = checkpoint_open(false, CurrentAgent { agent: Compared { actual: &2u8, expected: &1u8, equal: same }, status: AgentStatus::Ready, stored_generation: Some(3), generation: Some(3) });
    let restarting = checkpoint_open(false, CurrentAgent { agent: Compared { actual: &1u8, expected: &1u8, equal: same }, status: AgentStatus::Restarting, stored_generation: Some(3), generation: Some(3) });
    let superseded = checkpoint_open(false, CurrentAgent { agent: Compared { actual: &1u8, expected: &1u8, equal: same }, status: AgentStatus::Ready, stored_generation: Some(4), generation: Some(3) });
    let unstarted = checkpoint_open(false, CurrentAgent { agent: Compared { actual: &1u8, expected: &1u8, equal: same }, status: AgentStatus::Ready, stored_generation: Some(0), generation: None });
    let first = checkpoint_open(false, CurrentAgent { agent: Compared { actual: &1u8, expected: &1u8, equal: same }, status: AgentStatus::Ready, stored_generation: None, generation: None });
    assert(exact && !changed && ordinary && !restarting && !superseded && !unstarted && first); // checks checkpoint_open_rule as log-checkpoint-open with log_checkpoint_client::a_checkpoint_needs_the_present_runtime in agent_log_checkpoint::a_checkpoint_needs_the_present_runtime
}

pub fn only_a_quiet_checkpoint_moves_its_anchor() {
    let moved = reanchors(false, Some(&1u8), &1u8, same);
    let other = reanchors(false, Some(&2u8), &1u8, same);
    let fixed = reanchors(false, None, &1u8, same);
    let mutated = reanchors(true, Some(&1u8), &1u8, same);
    assert(moved && !other && !fixed && !mutated); // checks checkpoint_reanchor_rule as log-checkpoint-reanchor with log_checkpoint_client::only_a_quiet_checkpoint_moves_its_anchor in agent_log_checkpoint::only_a_quiet_checkpoint_moves_its_anchor
}

pub fn a_checkpoint_follows_what_was_read() {
    let exact = checkpoint_unchanged(Compared { actual: &1u8, expected: &1u8, equal: same }, Compared { actual: &2u8, expected: &2u8, equal: same }, AgentStatus::Working);
    let agent = checkpoint_unchanged(Compared { actual: &9u8, expected: &1u8, equal: same }, Compared { actual: &2u8, expected: &2u8, equal: same }, AgentStatus::Working);
    let checkpoint = checkpoint_unchanged(Compared { actual: &1u8, expected: &1u8, equal: same }, Compared { actual: &9u8, expected: &2u8, equal: same }, AgentStatus::Working);
    let ended = checkpoint_unchanged(Compared { actual: &1u8, expected: &1u8, equal: same }, Compared { actual: &2u8, expected: &2u8, equal: same }, AgentStatus::Stopped);
    assert(exact && !agent && !checkpoint && !ended); // checks checkpoint_unchanged_rule as log-checkpoint-unchanged with log_checkpoint_client::a_checkpoint_follows_what_was_read in agent_log_checkpoint::a_checkpoint_follows_what_was_read
}

pub fn a_checkpoint_of_another_agent_is_refused(own: &str, other: &str)
    requires own@ != other@,
{
    let same = updates_own_agent(own, own);
    let foreign = updates_own_agent(other, own);
    assert(same && !foreign); // checks checkpoint_own_rule as log-checkpoint-own with log_checkpoint_client::a_checkpoint_of_another_agent_is_refused in agent_log_checkpoint::a_checkpoint_of_another_agent_is_refused
}

pub fn a_quiet_checkpoint_changes_no_log() {
    let still = describes_work(CheckpointedWork { mutation: false, checkpoint: Compared { actual: &1u8, expected: &1u8, equal: same }, appended: 0, closes_turn: false });
    let appends = describes_work(CheckpointedWork { mutation: false, checkpoint: Compared { actual: &1u8, expected: &1u8, equal: same }, appended: 1, closes_turn: false });
    let closes = describes_work(CheckpointedWork { mutation: false, checkpoint: Compared { actual: &1u8, expected: &1u8, equal: same }, appended: 0, closes_turn: true });
    let stored = describes_work(CheckpointedWork { mutation: true, checkpoint: Compared { actual: &1u8, expected: &1u8, equal: same }, appended: 1, closes_turn: true });
    let other = describes_work(CheckpointedWork { mutation: true, checkpoint: Compared { actual: &2u8, expected: &1u8, equal: same }, appended: 1, closes_turn: true });
    assert(still && !appends && !closes && stored && !other); // checks checkpoint_work_rule as log-checkpoint-work with log_checkpoint_client::a_quiet_checkpoint_changes_no_log in agent_log_checkpoint::a_quiet_checkpoint_changes_no_log
}

pub fn a_checkpoint_is_written_once() {
    let quiet = checkpoint_write(false, true);
    let after = checkpoint_write(true, true);
    let installed = checkpoint_write(true, false);
    assert(quiet is OnReadRow && after is AfterPublication && installed is Installed); // checks log_checkpoint_write_rule as log-checkpoint-write with log_checkpoint_client::a_checkpoint_is_written_once in agent_log_checkpoint::a_checkpoint_is_written_once
}

pub fn a_turn_is_settled_once() {
    let stale = settles_once(&Authority::<u8, u8>::StaleTurn, true);
    let again = settles_once(&Authority::<u8, u8>::StaleTurn, false);
    let policy = settles_once(&Authority::<u8, u8>::TurnPolicy, false);
    let live = settles_once(&Authority::<u8, u8>::Live, false);
    assert(stale && !again && !policy && live); // checks checkpoint_once_rule as log-checkpoint-once with log_checkpoint_client::a_turn_is_settled_once in agent_log_checkpoint::a_turn_is_settled_once
}

pub fn a_closed_turn_settles_only_for_the_recorder_and_a_stale_turn() {
    let live = settles_turn(&Authority::<u8, u8>::Live, true);
    let open = settles_turn(&Authority::<u8, u8>::Live, false);
    let stale = settles_turn(&Authority::<u8, u8>::StaleTurn, true);
    let policy = settles_turn(&Authority::<u8, u8>::TurnPolicy, true);
    let reopen = settles_turn(&Authority::<u8, u8>::Reopen(1u8), true);
    let capacity = settles_turn(&Authority::<u8, u8>::Capacity(1u8), true);
    assert(live && !open && stale && !policy && !reopen && !capacity); // checks checkpoint_settlement_rule with log_checkpoint_client::a_closed_turn_settles_only_for_the_recorder_and_a_stale_turn in agent_log_checkpoint::each_authority_has_its_own_plan
}

}
