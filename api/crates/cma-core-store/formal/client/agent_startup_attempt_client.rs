use cma_core_store::agent_log_segments::startup_failure::attempt::rules::*;
use cma_core_store::agent_log_segments::startup_failure::scope_answer::rules::ScopeAnswer;
use cma_kit_mongo::transactions::CommitResolution;
use cma_operation_runner::fenced_timeout::Confirmed;
use vstd::prelude::*;

verus! {

pub fn a_confirmation_carries_what_was_written() {
    let applied = with_value(Confirmed::Applied(()), 7u8);
    let replayed = with_value(Confirmed::Replayed(()), 7u8);
    let stale = with_value(Confirmed::StaleFence, 7u8);
    let other = with_value(Confirmed::Superseded, 7u8);
    assert(applied == Confirmed::Applied(7u8) && replayed == Confirmed::Replayed(7u8) && stale is StaleFence && other is Superseded); // checks startup_confirmed_value_rule with agent_startup_attempt_client::a_confirmation_carries_what_was_written in agent_startup_attempt::a_confirmation_carries_what_was_written
}

pub fn only_a_current_write_is_committed(passing: bool) {
    let transient = |error: &u8| -> (again: bool) ensures again == passing, { passing };
    let applied: ScopeAnswer<WriteEnd<u8, u8, u8>> = write_end(Ok(Confirmed::Applied(7)), transient);
    let refused: ScopeAnswer<WriteEnd<u8, u8, u8>> = write_end(Ok(Confirmed::StaleFence), transient);
    let failed: ScopeAnswer<WriteEnd<u8, u8, u8>> = write_end(Err(3), transient);
    assert(applied == (ScopeAnswer::IfCurrent { current: WriteEnd::<u8, u8, u8>::Commit(7), lapsed: WriteEnd::<u8, u8, u8>::Abort(Ok(Some(Settled::Lapsed))) }) && refused == ScopeAnswer::Final(WriteEnd::<u8, u8, u8>::Abort(Ok(Some(Settled::Known(Confirmed::StaleFence))))) && failed == ScopeAnswer::Final(if passing { WriteEnd::<u8, u8, u8>::Abort(Ok(None)) } else { WriteEnd::<u8, u8, u8>::Abort(Err(3)) })); // checks startup_write_end_rule with agent_startup_attempt_client::only_a_current_write_is_committed in agent_startup_attempt::only_a_current_write_is_committed
}

pub fn a_commit_without_an_answer_stays_unknown() {
    let stored: Result<Option<Settled<u8, u8>>, u8> = commit_end(7, Some(CommitResolution::Committed));
    let again: Result<Option<Settled<u8, u8>>, u8> = commit_end(7, Some(CommitResolution::Retry(3)));
    let unknown: Result<Option<Settled<u8, u8>>, u8> = commit_end(7, Some(CommitResolution::Unknown(3)));
    let silent: Result<Option<Settled<u8, u8>>, u8> = commit_end(7, None);
    let failed: Result<Option<Settled<u8, u8>>, u8> = commit_end(7, Some(CommitResolution::Failed(3)));
    assert(stored == Ok::<_, u8>(Some(Settled::<u8, u8>::Committed(7))) && again == Ok::<Option<Settled<u8, u8>>, u8>(None) && unknown == Ok::<_, u8>(Some(Settled::Unknown(7u8, Some(3u8)))) && silent == Ok::<_, u8>(Some(Settled::<u8, u8>::Unknown(7, None))) && failed == Err::<Option<Settled<u8, u8>>, u8>(3)); // checks startup_commit_end_rule with agent_startup_attempt_client::a_commit_without_an_answer_stays_unknown in agent_startup_attempt::a_commit_without_an_answer_stays_unknown
}

pub fn a_commit_without_a_read_back_needs_an_answer() {
    let stored: Result<bool, u8> = final_commit(CommitResolution::Committed);
    let again: Result<bool, u8> = final_commit(CommitResolution::Retry(3));
    let unknown: Result<bool, u8> = final_commit(CommitResolution::Unknown(4));
    let failed: Result<bool, u8> = final_commit(CommitResolution::Failed(5));
    assert(stored == Ok::<bool, u8>(true) && again == Ok::<bool, u8>(false) && unknown == Err::<bool, u8>(4) && failed == Err::<bool, u8>(5)); // checks startup_final_commit_rule with agent_startup_attempt_client::a_commit_without_a_read_back_needs_an_answer in agent_startup_attempt::a_commit_without_a_read_back_needs_an_answer
}

pub fn only_a_stored_write_ends_a_read_with_a_commit() {
    let stored: ReadEnd<u8, u8, u8> = read_end(Ok(Some(Confirmed::Replayed(7))));
    let stale: ReadEnd<u8, u8, u8> = read_end(Ok(Some(Confirmed::StaleFence)));
    let absent: ReadEnd<u8, u8, u8> = read_end(Ok(None));
    let failed: ReadEnd<u8, u8, u8> = read_end(Err(3));
    assert(stored == ReadEnd::<u8, u8, u8>::Commit(7) && stale == ReadEnd::<u8, u8, u8>::Abort(Ok(Seen::Known(Confirmed::StaleFence))) && absent == ReadEnd::<u8, u8, u8>::Abort(Ok(Seen::Absent)) && failed == ReadEnd::<u8, u8, u8>::Abort(Err(3))); // checks startup_read_end_rule with agent_startup_attempt_client::only_a_stored_write_ends_a_read_with_a_commit in agent_startup_attempt::only_a_stored_write_ends_a_read_with_a_commit
}

pub fn a_read_counts_only_after_its_own_commit() {
    let stored: Seen<u8, u8> = read_commit(7, Some(CommitResolution::Committed));
    let again: Seen<u8, u8> = read_commit(7, Some(CommitResolution::Retry(3)));
    let unknown: Seen<u8, u8> = read_commit(7, Some(CommitResolution::Unknown(4)));
    let silent: Seen<u8, u8> = read_commit(7, None);
    assert(stored == Seen::<u8, u8>::Stored(7) && again == Seen::<u8, u8>::Unconfirmed(Some(3)) && unknown == Seen::<u8, u8>::Unconfirmed(Some(4)) && silent == Seen::<u8, u8>::Unconfirmed(None)); // checks startup_read_commit_rule with agent_startup_attempt_client::a_read_counts_only_after_its_own_commit in agent_startup_attempt::a_read_counts_only_after_its_own_commit
}

pub fn an_overtaken_failure_is_read_back() {
    let stored = failed_answer::<u8>(Settled::Committed(()));
    let lapsed = failed_answer::<u8>(Settled::Lapsed);
    let overtaken = failed_answer::<u8>(Settled::Known(Confirmed::Superseded));
    let stale = failed_answer::<u8>(Settled::Known(Confirmed::StaleFence));
    let unknown = failed_answer::<u8>(Settled::Unknown((), None));
    assert(stored == FailedAnswer::Known(Confirmed::Applied(())) && lapsed == FailedAnswer::Known(Confirmed::Superseded) && overtaken == (FailedAnswer::ReadBack { commit_unknown: false }) && stale == FailedAnswer::Known(Confirmed::StaleFence) && unknown == (FailedAnswer::ReadBack { commit_unknown: true })); // checks startup_failed_answer_rule with agent_startup_attempt_client::an_overtaken_failure_is_read_back in agent_startup_attempt::an_overtaken_failure_is_read_back
}

pub fn an_unknown_failure_is_never_a_refusal() {
    let errors = Unanswered { conflict: 4u8, unconfirmed: 5u8 };
    let stored = failed_read::<u8, u8>(Seen::Stored(()), true, errors);
    let missing = failed_read::<u8, u8>(Seen::Absent, true, errors);
    let unsent = failed_read::<u8, u8>(Seen::Absent, false, errors);
    let expired = failed_read::<u8, u8>(Seen::Expired, false, errors);
    assert(stored == (ScopeAnswer::IfCurrent { current: Ok::<_, u8>(Confirmed::Replayed(())), lapsed: Ok::<_, u8>(Confirmed::Superseded) }) && missing == ScopeAnswer::Final(Err::<Confirmed<()>, _>(5u8)) && unsent == ScopeAnswer::Final(Ok::<_, u8>(Confirmed::Superseded)) && expired == ScopeAnswer::Final(Err::<Confirmed<()>, _>(4u8))); // checks startup_failed_read_rule with agent_startup_attempt_client::an_unknown_failure_is_never_a_refusal in agent_startup_attempt::an_unknown_failure_is_never_a_refusal
}

pub fn a_purge_needs_its_stored_reservation() {
    let stored = reserved_answer::<u8, u8>(Settled::Committed(7));
    let refused = reserved_answer::<u8, u8>(Settled::Known(Confirmed::StaleFence));
    let unknown = reserved_answer::<u8, u8>(Settled::Unknown(7, None));
    assert(stored == (ScopeAnswer::IfCurrent { current: Reserved::Send(7u8), lapsed: Reserved::Nothing }) && refused == ScopeAnswer::Final(Reserved::<u8>::Nothing) && unknown == ScopeAnswer::Final(Reserved::ReadBack(7u8))); // checks startup_reserved_answer_rule with agent_startup_attempt_client::a_purge_needs_its_stored_reservation in agent_startup_attempt::a_purge_needs_its_stored_reservation
}

pub fn an_unknown_reservation_permits_no_purge() {
    let stored = reserved_read::<u8, u8>(Seen::Stored(7));
    let other = reserved_read::<u8, u8>(Seen::Known(Confirmed::Superseded));
    let absent = reserved_read::<u8, u8>(Seen::Absent);
    let silent = reserved_read::<u8, u8>(Seen::Unconfirmed(None));
    assert(stored == (ScopeAnswer::IfCurrent { current: Some(Some(7u8)), lapsed: Some(None::<u8>) }) && other == ScopeAnswer::Final(Some(None::<u8>)) && absent == ScopeAnswer::Final(None::<Option<u8>>) && silent == ScopeAnswer::Final(None::<Option<u8>>)); // checks startup_reserved_read_rule with agent_startup_attempt_client::an_unknown_reservation_permits_no_purge in agent_startup_attempt::an_unknown_reservation_permits_no_purge
}

pub fn only_an_unknown_hold_is_read_back() {
    let stored = held_answer::<u8, u8>(Settled::Committed(7));
    let stale = held_answer::<u8, u8>(Settled::Known(Confirmed::StaleFence));
    let unknown = held_answer::<u8, u8>(Settled::Unknown(7, Some(3)));
    assert(stored == Ok::<_, (u8, Option<u8>)>(Confirmed::Applied(())) && stale == Ok::<_, (u8, Option<u8>)>(Confirmed::StaleFence) && unknown == Err::<Confirmed<()>, _>((7u8, Some(3u8)))); // checks startup_held_answer_rule with agent_startup_attempt_client::only_an_unknown_hold_is_read_back in agent_startup_attempt::only_an_unknown_hold_is_read_back
}

pub fn a_hold_that_is_not_found_has_no_answer() {
    let stored = held_read::<u8>(Seen::Stored(()));
    let absent = held_read::<u8>(Seen::Absent);
    let silent = held_read::<u8>(Seen::Unconfirmed(None));
    let failed = held_read::<u8>(Seen::Unconfirmed(Some(3)));
    assert(stored == (ScopeAnswer::IfCurrent { current: Ok::<Option<Confirmed<()>>, u8>(Some(Confirmed::Replayed(()))), lapsed: Ok::<Option<Confirmed<()>>, u8>(Some(Confirmed::Superseded)) }) && absent == ScopeAnswer::Final(Ok::<Option<Confirmed<()>>, u8>(None)) && silent == ScopeAnswer::Final(Ok::<Option<Confirmed<()>>, u8>(None)) && failed == ScopeAnswer::Final(Err::<Option<Confirmed<()>>, u8>(3))); // checks startup_held_read_rule with agent_startup_attempt_client::a_hold_that_is_not_found_has_no_answer in agent_startup_attempt::a_hold_that_is_not_found_has_no_answer
}

/// The same inputs have one answer.
proof fn write_end_has_one_answer<T, D, E, Call1: FnOnce(&E) -> bool>(
    written: Result<Confirmed<T>, E>, transient: Call1, one: ScopeAnswer<WriteEnd<T, D, E>>, other: ScopeAnswer<WriteEnd<T, D, E>>,
)
    requires
        written matches Err(error) ==> cma_core_store::rules::answers_one_result_to(transient, &error),
        startup_write_end_rule(written, transient, one),
        startup_write_end_rule(written, transient, other),
    ensures
        one == other,
{
}

fn an_attempt_starts_before_its_deadline() {
    let early = attempt_starts(Some(1));
    let reached = attempt_starts(Some(0));
    let waiting = attempt_starts(None);
    assert(early && !reached && !waiting); // checks startup_attempt_turn_rule with agent_startup_attempt_client::an_attempt_starts_before_its_deadline in agent_startup_attempt::an_attempt_starts_only_before_its_deadline
}

fn a_late_call_keeps_its_session_for_the_cleanup() {
    let ended = step_stage::<u8, bool>(Some(Ok(7)));
    let refused = step_stage::<u8, bool>(Some(Err(true)));
    let late = step_stage::<u8, bool>(None);
    assert(ended == StepStage::<u8, bool>::Ended(7) && refused == StepStage::<u8, bool>::Disarm(true) && late is Quarantine); // checks startup_step_stage_rule with agent_startup_attempt_client::a_late_call_keeps_its_session_for_the_cleanup in agent_startup_attempt::a_deadline_hands_the_session_to_its_cleanup
}

} // verus!
