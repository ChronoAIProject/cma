verus! {

pub open spec fn dispatch_fence(order: AgentInputOrder, result: AgentInputOrder) -> bool {
    &&& !(result is AfterLatestTurn)
    &&& (!(order is AfterLatestTurn) ==> result == order)
    &&& match (order, result) {
        (AgentInputOrder::AfterLatestTurn { turn_sequence: reserved },
            AgentInputOrder::AfterTurn { turn_sequence: dispatched }) =>
            dispatched == Some(reserved),
        (AgentInputOrder::AfterLatestTurn { .. }, _) => false,
        _ => true,
    }
}

}
