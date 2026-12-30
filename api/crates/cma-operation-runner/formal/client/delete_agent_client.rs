use cma_operation_runner::fenced_timeout::delete_agent_rules::{
    control_retry_delay, control_retry_write_delay, delete_purge_action, DeletePurgeAction,
    DeletePurgeFailure,
};
use vstd::prelude::*;

verus! {

pub fn only_a_purge_receipt_can_settle<R, E>(reply: Result<Option<R>, DeletePurgeFailure<E>>) {
    let ghost received = reply;
    let chosen = delete_purge_action(reply);
    let ghost exact = match &chosen {
        DeletePurgeAction::Settle(receipt) => received == Ok(Some(*receipt)),
        DeletePurgeAction::AwaitingQuiescence => received == Ok(None),
        DeletePurgeAction::StaleFence => received == Err(DeletePurgeFailure::StaleFence),
        DeletePurgeAction::Superseded => received == Err(DeletePurgeFailure::AccessRevoked),
        DeletePurgeAction::Retry(error) => received == Err(DeletePurgeFailure::Retryable(*error)),
    };
    let timeout = delete_purge_action::<u64, u64>(Ok(None));
    let purge = delete_purge_action::<u64, u64>(Ok(Some(17)));
    let failure = delete_purge_action::<u64, u64>(Err(DeletePurgeFailure::Retryable(29)));
    let revoked = delete_purge_action::<u64, u64>(Err(DeletePurgeFailure::AccessRevoked));
    assert(exact && timeout is AwaitingQuiescence); // checks delete_purge_action_result with delete_agent_client::only_a_purge_receipt_can_settle in fenced_timeout::delete_agent::delete_settlement_waits_for_the_exact_purge_reply
    assert(purge matches DeletePurgeAction::Settle(17));
    assert(failure matches DeletePurgeAction::Retry(29));
    assert(revoked is Superseded);
}

pub fn receiver_retry_keeps_hold_priority_and_configured_precision(
    hold: bool, stop: bool, configured_ns: u128,
) {
    let selected = control_retry_delay(hold, stop, configured_ns);
    let ghost expected = if hold && configured_ns < 30_000_000_000 {
        Some(30u64)
    } else if !hold && stop && configured_ns > 1_000_000_000 {
        Some(1u64)
    } else {
        None
    };
    let held_stop = control_retry_delay(true, true, 1_000_000_001u128);
    let capped_stop = control_retry_delay(false, true, 1_000_000_001u128);
    let ordinary_delete = control_retry_delay(false, false, 1_000_000_001u128);
    let equality = control_retry_delay(true, true, 30_000_000_000u128);
    assert(selected == expected && equality is None && held_stop == Some(30u64)); // checks control_retry_delay_result with delete_agent_client::receiver_retry_keeps_hold_priority_and_configured_precision in fenced_timeout::delete_agent::receiver_retry_preserves_the_floor_cap_and_exact_duration
    assert(capped_stop == Some(1u64));
    assert(ordinary_delete is None);
}

pub fn guarded_retry_writes_the_policy_delay_only_after_parking(base: u128, policy: u128) {
    let ordinary = control_retry_write_delay(base, policy, false);
    let parked = control_retry_write_delay(base, policy, true);
    let below_budget = control_retry_write_delay(1_000_000_001u128, 16_000_000_016u128, false);
    let probe = control_retry_write_delay(1_000_000_001u128, 1_800_000_000_000u128, true);
    assert(ordinary == base && parked == policy && below_budget == 1_000_000_001 && probe == 1_800_000_000_000); // checks control_retry_write_delay_result with delete_agent_client::guarded_retry_writes_the_policy_delay_only_after_parking in fenced_timeout::delete_agent::receiver_retry_passes_the_base_until_the_policy_parks
}

}
