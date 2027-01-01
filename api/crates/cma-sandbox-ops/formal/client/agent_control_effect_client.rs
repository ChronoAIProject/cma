use vstd::prelude::*;

use cma_operation_runner::fenced_timeout::{
    delete_agent_rules::DeletePurgeFailure, restart_agent_rules::RestartProviderError,
    stop_agent_rules::StopReply,
};
use cma_sandbox_ops::agent_worker::control_effect_rules::{
    timed_delete_reply, timed_stop_reply,
};

verus! {

pub fn check_timed_stop_reply_rule() {
    let accepted = timed_stop_reply::<u64, u64>(Some(Ok(81)));
    let retry = timed_stop_reply::<u64, u64>(Some(Err(RestartProviderError::Other(29))));
    let stale = timed_stop_reply::<u64, u64>(Some(Err(RestartProviderError::StaleFence)));
    let revoked = timed_stop_reply::<u64, u64>(Some(Err(RestartProviderError::AccessRevoked)));
    let expired = timed_stop_reply::<u64, u64>(None);
    let ghost expected = accepted == StopReply::Accepted(81) && retry == StopReply::Failed(29)
        && stale is StaleFence && revoked is AccessRevoked && expired is TimedOut;
    assert(expected); // checks timed_stop_reply_rule with check_timed_stop_reply_rule in control_effects::numbered_stop_delete_preserve_provider_replies
}

pub fn check_timed_delete_reply_rule() {
    let accepted = timed_delete_reply::<u64, u64>(Some(Ok(47)));
    let retry = timed_delete_reply::<u64, u64>(Some(Err(RestartProviderError::Other(73))));
    let stale = timed_delete_reply::<u64, u64>(Some(Err(RestartProviderError::StaleFence)));
    let revoked = timed_delete_reply::<u64, u64>(Some(Err(RestartProviderError::AccessRevoked)));
    let expired = timed_delete_reply::<u64, u64>(None);
    let ghost expected = accepted == Ok(Some(47)) && retry == Err(DeletePurgeFailure::Retryable(73))
        && stale == Err(DeletePurgeFailure::StaleFence)
        && revoked == Err(DeletePurgeFailure::AccessRevoked) && expired == Ok(None);
    assert(expected); // checks timed_delete_reply_rule with check_timed_delete_reply_rule in control_effects::numbered_stop_delete_preserve_provider_replies
}

}
