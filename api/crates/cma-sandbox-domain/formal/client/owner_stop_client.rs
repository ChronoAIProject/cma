use cma_sandbox_domain::agent::owner_stop::{interrupted_message, interrupted_message_rule, stopped_turn, stopped_turn_rule};
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_domain::store::AgentStopReason;
use vstd::prelude::*;

verus! {

pub fn check_stopped_turn(turn: u64) {
    let ended = stopped_turn(AgentStatus::Stopping, Some(&AgentStopReason::Owner), Some(MajorOpKind::StopAgent), Some(turn));
    let operator = stopped_turn(AgentStatus::Stopping, Some(&AgentStopReason::Operator), Some(MajorOpKind::StopAgent), Some(turn));
    let deleting = stopped_turn(AgentStatus::Stopping, Some(&AgentStopReason::Owner), Some(MajorOpKind::DeleteAgent), Some(turn));
    let stopped = stopped_turn(AgentStatus::Stopped, Some(&AgentStopReason::Owner), Some(MajorOpKind::StopAgent), Some(turn));
    let ghost exact = ended == Some(turn) && operator is None && deleting is None && stopped is None;
    assert(exact); // checks stopped_turn_rule with owner_stop_client::check_stopped_turn in owner_stop::only_the_stop_of_the_owner_ends_the_turn
}

pub fn check_interrupted_message(turn: u64, other: u64)
    requires turn != other,
{
    let settles = interrupted_message(FirstMessageDelivery::WriteConfirmed, Some(turn), Some(turn));
    let later = interrupted_message(FirstMessageDelivery::WriteConfirmed, Some(turn), Some(other));
    let failed = interrupted_message(FirstMessageDelivery::Failed, Some(turn), Some(turn));
    let unsent = interrupted_message(FirstMessageDelivery::Queued, None, None);
    let ghost exact = settles && !later && !failed && !unsent;
    assert(exact); // checks interrupted_message_rule with owner_stop_client::check_interrupted_message in owner_stop::only_the_open_message_of_the_ended_turn_is_settled
}

} // verus!
