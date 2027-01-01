use cma_core_store::agent_log_segments::startup_failure::notice::evidence::rules::*;
use cma_core_store::agent_log_segments::startup_failure::notice::publication::rules::*;
use cma_operation_runner::fenced_timeout::Confirmed;
use vstd::prelude::*;

verus! {

pub fn a_startup_repeats_only_its_own_notice(own: &str, other: &str, open: &str, next: &str)
    requires own@ != other@, open@ != next@,
{
    let notice = StoredNotice {
        operation: Some(own), payload: Some(open), prior: Some(7), origin: Some(2), revision: Some(8), position: Some(4),
    };
    let none = notice_replay(None, own, 2, open, 8);
    let replay = notice_replay(Some(&notice), own, 2, open, 8);
    let foreign = notice_replay(Some(&notice), other, 2, open, 8);
    let another = notice_replay(Some(&notice), own, 2, next, 8);
    let taken = notice_replay(Some(&notice), own, 3, open, 8);
    let ahead = notice_replay(Some(&notice), own, 2, open, 7);
    let gap = notice_replay(Some(&StoredNotice { prior: Some(6), ..notice }), own, 2, open, 8);
    let unnamed = notice_replay(Some(&StoredNotice { operation: None, ..notice }), own, 2, open, 8);
    let unread = notice_replay(Some(&StoredNotice { revision: None, prior: None, ..notice }), own, 2, open, 8);
    let large = notice_replay(Some(&notice), own, 0x8000_0000_0000_0000, open, 8);
    assert(none is New && foreign is New);
    assert(another is Conflict && taken is Conflict && ahead is Conflict && gap is Conflict);
    assert(replay is Replay && unnamed == NoticeReplay::Unreadable(NoticeField::Operation) && unread == NoticeReplay::Unreadable(NoticeField::Revision) && large == NoticeReplay::TooLarge(NoticeNumber::Origin(0x8000_0000_0000_0000))); // checks startup_notice_replay_rule with agent_startup_sign_in_client::a_startup_repeats_only_its_own_notice in agent_startup_sign_in::a_startup_repeats_only_its_own_notice
}

pub fn a_repeated_notice_needs_its_waiting_sandbox_and_its_row(row: Option<bool>) {
    let first = replay_step(true, None);
    let recorded = replay_step(true, Some(true));
    let missing = replay_step(true, Some(false));
    let signed_in = replay_step(false, row);
    assert(first is ReadLog && recorded is Replayed && missing is Conflict && signed_in is Conflict); // checks startup_replay_step_rule with agent_startup_sign_in_client::a_repeated_notice_needs_its_waiting_sandbox_and_its_row in agent_startup_sign_in::a_repeated_notice_needs_its_waiting_sandbox_and_its_row
}

pub fn only_the_revision_of_a_workspace_may_advance(same: bool) {
    let otherwise = || -> (equal: bool) ensures equal == same, { same };
    let later = workspace_follows(4, 3, otherwise);
    let equal = workspace_follows(3, 3, otherwise);
    let earlier = workspace_follows(2, 3, otherwise);
    assert(later == same && equal == same && !earlier); // checks startup_notice_workspace_rule with agent_startup_sign_in_client::only_the_revision_of_a_workspace_may_advance in agent_startup_sign_in::only_the_revision_of_a_workspace_may_advance
}

pub fn only_a_later_agent_can_differ_from_its_claim() {
    let claimed = agent_since(true, 7, 7);
    let noticed = agent_since(true, 7, 8);
    let later = agent_since(false, 7, 8);
    let changed = agent_since(false, 7, 7);
    assert(claimed is Claimed && noticed is Claimed && later is Later && changed is Other); // checks startup_agent_since_rule with agent_startup_sign_in_client::only_a_later_agent_can_differ_from_its_claim in agent_startup_sign_in::an_owner_may_rename_an_agent_and_write_to_it_during_its_open
}

pub fn a_claimed_message_is_never_new() {
    let new = new_first_message(None, Some(&3u8));
    let claimed = new_first_message(Some(&3u8), Some(&4u8));
    let none = new_first_message::<u8>(None, None);
    assert(new == Some(&3u8) && claimed is None && none is None); // checks startup_new_message_rule with agent_startup_sign_in_client::a_claimed_message_is_never_new in agent_startup_sign_in::an_owner_may_rename_an_agent_and_write_to_it_during_its_open
}

pub fn a_new_message_waits_untouched() {
    let message = NewMessage {
        claimed_command: false, claimed_hold: false, bound: true, pending: true, queued: true, attempt: 0, recovery: 0,
    };
    let waits = new_message_waits(message);
    let claimed = new_message_waits(NewMessage { claimed_command: true, ..message });
    let held = new_message_waits(NewMessage { claimed_hold: true, ..message });
    let unbound = new_message_waits(NewMessage { bound: false, ..message });
    let settled = new_message_waits(NewMessage { pending: false, ..message });
    let sent = new_message_waits(NewMessage { queued: false, ..message });
    let tried = new_message_waits(NewMessage { attempt: 1, ..message });
    let recovered = new_message_waits(NewMessage { recovery: 1, ..message });
    assert(waits && !claimed && !held && !unbound && !settled && !sent && !tried && !recovered); // checks startup_message_waits_rule with agent_startup_sign_in_client::a_new_message_waits_untouched in agent_startup_sign_in::a_new_first_message_must_still_wait
}

pub fn a_notice_adds_its_own_row_to_the_position() {
    let none = position_with_notice(4, None);
    let own = position_with_notice(4, Some(Some(5)));
    let older = position_with_notice(4, Some(Some(4)));
    let unread = position_with_notice(4, Some(None));
    let full = position_with_notice(u64::MAX, Some(Some(5)));
    let large = position_with_notice(0x7fff_ffff_ffff_ffff, Some(Some(5)));
    assert(none == Ok::<u64, NumbersRefusal>(4) && own == Ok::<u64, NumbersRefusal>(5));
    assert(older == Ok::<u64, NumbersRefusal>(4) && unread == Ok::<u64, NumbersRefusal>(4) && full == Err::<u64, _>(NumbersRefusal::LastPosition) && large == Err::<u64, _>(NumbersRefusal::TooLarge(NoticeNumber::Position(0x8000_0000_0000_0000)))); // checks startup_notice_head_rule with agent_startup_sign_in_client::a_notice_adds_its_own_row_to_the_position in agent_startup_sign_in::a_notice_adds_its_own_row_to_the_position
}

pub fn a_repeated_notice_is_committed_too() {
    let transient = |error: &u8| -> (again: bool) ensures again == (*error == 3), { *error == 3 };
    let applied = notice_end(Ok(Confirmed::Applied(())), transient);
    let replayed = notice_end(Ok(Confirmed::Replayed(())), transient);
    let stale = notice_end(Ok(Confirmed::StaleFence), transient);
    let again = notice_end(Err(3u8), transient);
    let failed = notice_end(Err(4u8), transient);
    assert(applied == NoticeEnd::<u8>::Commit(Confirmed::Applied(())) && replayed == NoticeEnd::<u8>::Commit(Confirmed::Replayed(())) && stale == NoticeEnd::<u8>::Abort(Ok(Confirmed::StaleFence)) && again is Again && failed == NoticeEnd::<u8>::Abort(Err(4u8))); // checks startup_notice_end_rule with agent_startup_sign_in_client::a_repeated_notice_is_committed_too in agent_startup_sign_in::a_repeated_notice_is_committed_too
}

pub fn a_notice_counts_only_for_a_current_operation(current: bool) {
    let live = || -> (held: bool) ensures held == current, { current };
    let committed = notice_answer(true, Confirmed::Applied(()), live);
    let aborted = notice_answer(false, Confirmed::Applied(()), live);
    assert(aborted is None && committed == Some(if current { Confirmed::Applied(()) } else { Confirmed::Superseded })); // checks startup_notice_answer_rule with agent_startup_sign_in_client::a_notice_counts_only_for_a_current_operation in agent_startup_sign_in::a_notice_counts_only_for_a_current_operation
}

/// The same inputs have one answer.
proof fn workspace_follows_has_one_answer<Call2: FnOnce() -> bool>(
    held: u64, claimed: u64, same_otherwise: Call2, one: bool, other: bool,
)
    requires
        cma_core_store::rules::answers_one_result(same_otherwise),
        startup_notice_workspace_rule(held, claimed, same_otherwise, one),
        startup_notice_workspace_rule(held, claimed, same_otherwise, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn notice_end_has_one_answer<E, Call1: FnOnce(&E) -> bool>(
    written: Result<Confirmed<()>, E>, transient: Call1, one: NoticeEnd<E>, other: NoticeEnd<E>,
)
    requires
        written matches Err(error) ==> cma_core_store::rules::answers_one_result_to(transient, &error),
        startup_notice_end_rule(written, transient, one),
        startup_notice_end_rule(written, transient, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn notice_answer_has_one_answer<Call2: FnOnce() -> bool>(
    committed: bool, confirmed: Confirmed<()>, current: Call2, one: Option<Confirmed<()>>, other: Option<Confirmed<()>>,
)
    requires
        cma_core_store::rules::answers_one_result(current),
        startup_notice_answer_rule(committed, confirmed, current, one),
        startup_notice_answer_rule(committed, confirmed, current, other),
    ensures
        one == other,
{
}

}
