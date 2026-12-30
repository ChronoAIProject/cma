use cma_sandbox_domain::runtime_loss_disposition::runtime_loss_disposition;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

pub fn check_runtime_loss_disposition(status: AgentStatus, pending: bool, conversation: bool) {
    let disposition = runtime_loss_disposition(true, status, pending, conversation);
    assert((status is Starting || status is Stopping || pending) ==> disposition is PreservePending); // checks runtime_loss_disposition_rule with runtime_loss_disposition_client::check_runtime_loss_disposition in runtime_loss_disposition::runtime_loss_preserves_pending_custody_before_pausing
    assert(disposition is PauseConversation ==> conversation && !pending && !(status is Starting || status is Stopping));
    let stopped = runtime_loss_disposition(false, AgentStatus::Starting, true, true);
    let starting = runtime_loss_disposition(true, AgentStatus::Starting, false, false);
    let cleaning = runtime_loss_disposition(true, AgentStatus::Stopping, false, true);
    let paused = runtime_loss_disposition(true, AgentStatus::Ready, false, true);
    assert(stopped is Stop && starting is PreservePending && cleaning is PreservePending && paused is PauseConversation);
}

}
