use cma_core_store::agent_log_segments::startup_failure::attempt::rules::*;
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

pub fn only_a_current_write_is_committed(live: bool, passing: bool) {
    let current = || -> (held: bool) ensures held == live, { live };
    let transient = |error: &u8| -> (again: bool) ensures again == passing, { passing };
    let applied: WriteEnd<u8, u8, u8> = write_end(Ok(Confirmed::Applied(7)), transient, current);
    let refused: WriteEnd<u8, u8, u8> = write_end(Ok(Confirmed::StaleFence), transient, current);
    let failed: WriteEnd<u8, u8, u8> = write_end(Err(3), transient, current);
    assert(applied == (if live { WriteEnd::<u8, u8, u8>::Commit(7) } else { WriteEnd::Abort(Ok(Some(Settled::Lapsed))) }) && refused == WriteEnd::<u8, u8, u8>::Abort(Ok(Some(Settled::Known(Confirmed::StaleFence)))) && failed == (if passing { WriteEnd::<u8, u8, u8>::Abort(Ok(None)) } else { WriteEnd::Abort(Err(3)) })); // checks startup_write_end_rule with agent_startup_attempt_client::only_a_current_write_is_committed in agent_startup_attempt::only_a_current_write_is_committed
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

pub fn an_unknown_failure_is_never_a_refusal(live: bool) {
    let current = || -> (held: bool) ensures held == live, { live };
    let errors = Unanswered { conflict: 4u8, unconfirmed: 5u8 };
    let stored = failed_read::<u8, u8>(Seen::Stored(()), true, current, errors);
    let missing = failed_read::<u8, u8>(Seen::Absent, true, current, errors);
    let unsent = failed_read::<u8, u8>(Seen::Absent, false, current, errors);
    let expired = failed_read::<u8, u8>(Seen::Expired, false, current, errors);
    assert(stored == Ok::<_, u8>(if live { Confirmed::Replayed(()) } else { Confirmed::Superseded }) && missing == Err::<Confirmed<()>, _>(5u8) && unsent == Ok::<_, u8>(Confirmed::Superseded) && expired == Err::<Confirmed<()>, _>(4u8)); // checks startup_failed_read_rule with agent_startup_attempt_client::an_unknown_failure_is_never_a_refusal in agent_startup_attempt::an_unknown_failure_is_never_a_refusal
}

pub fn a_purge_needs_its_stored_reservation(live: bool) {
    let current = || -> (held: bool) ensures held == live, { live };
    let stored = reserved_answer::<u8, u8>(Settled::Committed(7), current);
    let refused = reserved_answer::<u8, u8>(Settled::Known(Confirmed::StaleFence), current);
    let unknown = reserved_answer::<u8, u8>(Settled::Unknown(7, None), current);
    assert(stored == (if live { Reserved::Send(7u8) } else { Reserved::Nothing }) && refused is Nothing && unknown == Reserved::ReadBack(7u8)); // checks startup_reserved_answer_rule with agent_startup_attempt_client::a_purge_needs_its_stored_reservation in agent_startup_attempt::a_purge_needs_its_stored_reservation
}

pub fn an_unknown_reservation_permits_no_purge(live: bool) {
    let current = || -> (held: bool) ensures held == live, { live };
    let stored = reserved_read::<u8, u8>(Seen::Stored(7), current);
    let other = reserved_read::<u8, u8>(Seen::Known(Confirmed::Superseded), current);
    let absent = reserved_read::<u8, u8>(Seen::Absent, current);
    let silent = reserved_read::<u8, u8>(Seen::Unconfirmed(None), current);
    assert(stored == Some(if live { Some(7u8) } else { None }) && other == Some(None::<u8>) && absent is None && silent is None); // checks startup_reserved_read_rule with agent_startup_attempt_client::an_unknown_reservation_permits_no_purge in agent_startup_attempt::an_unknown_reservation_permits_no_purge
}

pub fn only_an_unknown_hold_is_read_back() {
    let stored = held_answer::<u8, u8>(Settled::Committed(7));
    let stale = held_answer::<u8, u8>(Settled::Known(Confirmed::StaleFence));
    let unknown = held_answer::<u8, u8>(Settled::Unknown(7, Some(3)));
    assert(stored == Ok::<_, (u8, Option<u8>)>(Confirmed::Applied(())) && stale == Ok::<_, (u8, Option<u8>)>(Confirmed::StaleFence) && unknown == Err::<Confirmed<()>, _>((7u8, Some(3u8)))); // checks startup_held_answer_rule with agent_startup_attempt_client::only_an_unknown_hold_is_read_back in agent_startup_attempt::only_an_unknown_hold_is_read_back
}

pub fn a_hold_that_is_not_found_has_no_answer(live: bool) {
    let current = || -> (held: bool) ensures held == live, { live };
    let stored = held_read::<u8>(Seen::Stored(()), current);
    let absent = held_read::<u8>(Seen::Absent, current);
    let silent = held_read::<u8>(Seen::Unconfirmed(None), current);
    let failed = held_read::<u8>(Seen::Unconfirmed(Some(3)), current);
    assert(stored == Ok::<_, u8>(Some(if live { Confirmed::Replayed(()) } else { Confirmed::Superseded })) && absent == Ok::<Option<Confirmed<()>>, u8>(None) && silent == Ok::<Option<Confirmed<()>>, u8>(None) && failed == Err::<Option<Confirmed<()>>, u8>(3)); // checks startup_held_read_rule with agent_startup_attempt_client::a_hold_that_is_not_found_has_no_answer in agent_startup_attempt::a_hold_that_is_not_found_has_no_answer
}

/// The same inputs have one answer.
proof fn write_end_has_one_answer<T, D, E, Call1: FnOnce(&E) -> bool, Call2: FnOnce() -> bool>(
    written: Result<Confirmed<T>, E>, transient: Call1, current: Call2, one: WriteEnd<T, D, E>, other: WriteEnd<T, D, E>,
)
    requires
        written matches Err(error) ==> cma_core_store::rules::answers_one_result_to(transient, &error), cma_core_store::rules::answers_one_result(current),
        startup_write_end_rule(written, transient, current, one),
        startup_write_end_rule(written, transient, current, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn failed_read_has_one_answer<D, E, Call2: FnOnce() -> bool>(
    seen: Seen<(), D>, commit_unknown: bool, current: Call2, unanswered: Unanswered<E>, one: Result<Confirmed<()>, E>, other: Result<Confirmed<()>, E>,
)
    requires
        cma_core_store::rules::answers_one_result(current),
        startup_failed_read_rule(seen, commit_unknown, current, unanswered, one),
        startup_failed_read_rule(seen, commit_unknown, current, unanswered, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn reserved_answer_has_one_answer<T, D, Call1: FnOnce() -> bool>(
    settled: Settled<T, D>, current: Call1, one: Reserved<T>, other: Reserved<T>,
)
    requires
        cma_core_store::rules::answers_one_result(current),
        startup_reserved_answer_rule(settled, current, one),
        startup_reserved_answer_rule(settled, current, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn reserved_read_has_one_answer<T, D, Call1: FnOnce() -> bool>(
    seen: Seen<T, D>, current: Call1, one: Option<Option<T>>, other: Option<Option<T>>,
)
    requires
        cma_core_store::rules::answers_one_result(current),
        startup_reserved_read_rule(seen, current, one),
        startup_reserved_read_rule(seen, current, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn held_read_has_one_answer<D, Call1: FnOnce() -> bool>(
    seen: Seen<(), D>, current: Call1, one: Result<Option<Confirmed<()>>, D>, other: Result<Option<Confirmed<()>>, D>,
)
    requires
        cma_core_store::rules::answers_one_result(current),
        startup_held_read_rule(seen, current, one),
        startup_held_read_rule(seen, current, other),
    ensures
        one == other,
{
}

} // verus!
