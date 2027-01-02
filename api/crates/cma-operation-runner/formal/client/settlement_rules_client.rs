use cma_operation_runner::agent_ownership::settlement_rules::{
    challenge_end, challenge_path, challenge_reply_is_timely, first_error_of, first_terminal_receiver,
    receiver_leaves_registry, receiver_registration, recovery_wake_is_due, release_admission,
    stopped_receiver, successor_read_end, successor_read_is_due, ChallengePath, StoppedReceiver,
    SuccessorRead,
};
use cma_operation_runner::agent_ownership::Settlement as OwnerSettlement;
use cma_sandbox_contract::owner_protocol::{
    ReceiverCleanup as SettledCleanup, ReceiverConfirmationCustody as RegisteredConfirmation,
};
use cma_sandbox_domain::ownership::OwnershipError as SettlementError;

verus! {

pub fn check_owner_settlement() {
    let retried = successor_read_is_due(true, false, false);
    let drained = successor_read_is_due(false, true, false);
    let first = successor_read_is_due(false, false, false);
    assert(retried && drained && !first); // checks due_successor_read_result with check_owner_settlement in settlement_rules::a_successor_is_read_after_an_unfinished_attempt
    let proven = successor_read_end(Ok((Some(OwnerSettlement::Released), true)));
    let running = successor_read_end(Ok((Some(OwnerSettlement::Released), false)));
    let absent = successor_read_end(Ok((None, true)));
    let stale = successor_read_end(Err(SettlementError::Stale));
    assert(proven == SuccessorRead::Finish(OwnerSettlement::Released) && running is FallBack && absent is FallBack && stale is Refuse); // checks successor_read_result with check_owner_settlement in settlement_rules::only_a_proven_successor_finishes_without_the_receivers
    let free = release_admission(None);
    let barred = release_admission(Some(SettlementError::Stale));
    assert(free is Ok && barred == Err::<(), SettlementError>(SettlementError::Stale)); // checks release_admission_result with check_owner_settlement in settlement_rules::a_recorded_receiver_failure_bars_the_release
    let wakes = recovery_wake_is_due(OwnerSettlement::Released, true, true);
    let superseded = recovery_wake_is_due(OwnerSettlement::Superseded { newer_epoch: 7 }, true, true);
    let healthy = recovery_wake_is_due(OwnerSettlement::Released, false, true);
    assert(wakes && !superseded && !healthy); // checks due_recovery_wake_result with check_owner_settlement in settlement_rules::only_a_release_of_a_cancelled_receiver_wakes
}

pub fn check_challenged_owner() {
    let stale = receiver_registration(false, Some(RegisteredConfirmation::NeverSent), 0, 1);
    let full = receiver_registration(true, None, 1, 1);
    let new = receiver_registration(true, None, 0, 1);
    let again = receiver_registration(true, Some(RegisteredConfirmation::NeverSent), 1, 1);
    assert(stale is Refuse && full is Refuse && new is Insert && again is ReplaceUnsent); // checks current_registration_result with check_challenged_owner in settlement_rules::a_receiver_registers_only_with_a_current_owner
    let owner = challenge_end(5, Some(3), true);
    let caller = challenge_end(3, Some(3), true);
    let ended = challenge_end(5, Some(0), true);
    let storeless = challenge_end(5, Some(3), false);
    assert(owner is Some && owner->Some_0 is Owner && caller is Some && caller->Some_0 is Caller && ended is None && storeless is None); // checks challenge_end_result with check_challenged_owner in settlement_rules::the_earlier_deadline_ends_a_challenge
    let retained = challenge_path(true, Some(7u8));
    let owned = challenge_path::<u8>(true, None);
    let issued = challenge_path(false, Some(7u8));
    let direct = challenge_path::<u8>(false, None);
    assert(retained == ChallengePath::Retained(7u8) && owned is Owned && issued == ChallengePath::Issued(7u8) && direct is Direct); // checks challenge_path_result with check_challenged_owner in settlement_rules::the_policy_and_the_store_choose_the_write
    let timely = challenge_reply_is_timely(1, true);
    let late = challenge_reply_is_timely(0, true);
    let lost = challenge_reply_is_timely(1, false);
    assert(timely && !late && !lost); // checks timely_challenge_result with check_challenged_owner in settlement_rules::a_reply_counts_only_before_its_deadline
}

pub fn check_receiver_settlement() {
    let live = stopped_receiver::<u8, u8>(Ok(None));
    let settled = stopped_receiver::<u8, u8>(Ok(Some(7)));
    let failed = stopped_receiver::<u8, u8>(Err(9));
    assert(live is AskLive && settled == StoppedReceiver::<u8, u8>::Settled(7) && failed == StoppedReceiver::<u8, u8>::Failed(9)); // checks stopped_receiver_result with check_receiver_settlement in settlement_rules::only_a_missing_proof_asks_the_running_receiver
    let paused = receiver_leaves_registry(SettledCleanup::StoppedAfterPause);
    let missing = receiver_leaves_registry(SettledCleanup::NoReceiver);
    assert(paused && !missing); // checks leaving_receiver_result with check_receiver_settlement in settlement_rules::a_missing_receiver_stays_registered
    let kept = first_error_of(Some(1u8), 2);
    let only = first_error_of(None, 2u8);
    assert(kept == 1 && only == 2); // checks first_error_result with check_receiver_settlement in settlement_rules::the_first_error_is_reported
}

pub fn check_first_terminal_receiver() {
    let receivers = [("a", None), ("b", Some(1u8)), ("c", Some(2u8))];
    let ends = receivers.as_slice();
    assert(ends@[0].1 is None && ends@[1] == ("b", Some(1u8)) && ends@[2] == ("c", Some(2u8)));
    let first = first_terminal_receiver(ends);
    assert(first == Some(("b", 1u8))); // checks first_terminal_result with check_first_terminal_receiver in settlement_rules::the_first_ended_receiver_keeps_its_name_and_failure
}

}
