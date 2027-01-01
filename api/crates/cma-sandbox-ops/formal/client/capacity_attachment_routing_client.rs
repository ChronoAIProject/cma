use cma_sandbox_ops::capacity_attachment_routing::{
    recovery_attachment_route, RecoveryAttachmentAction as Action, RecoveryAttachmentFailure as Failure,
};
use vstd::prelude::*;

verus! {

pub fn check_recovery_attachment_route_rule(attachment: u64, error: u64) {
    let attached = recovery_attachment_route::<_, u64>(Some(Ok(attachment)));
    let timed_out = recovery_attachment_route::<u64, u64>(None);
    let unavailable = recovery_attachment_route::<u64, _>(Some(Err((Failure::Unavailable, error))));
    let conflict = recovery_attachment_route::<u64, _>(Some(Err((Failure::Conflict, error))));
    let full = recovery_attachment_route::<u64, _>(Some(Err((Failure::WorkspaceCapacityFull, error))));
    assert(attached == Action::Attached(attachment) && timed_out == Action::Retry && unavailable == Action::Retry && conflict == Action::Refuse(error) && full == Action::Refuse(error)); // checks recovery_attachment_route_rule with capacity_attachment_routing_client::check_recovery_attachment_route_rule in capacity_recovery_worker::only_timeout_and_unavailable_retry_the_same_claim
}

}
