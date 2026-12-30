use cma_operation_runner::fenced_timeout::delete_agent_rules::{
    delete_purge_action, DeletePurgeAction, DeletePurgeFailure,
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

}
