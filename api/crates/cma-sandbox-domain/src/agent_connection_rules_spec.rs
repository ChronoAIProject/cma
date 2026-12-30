use crate::first_message_shape::first_message_text_matches;

verus! {

pub open spec fn reconnect_incarnation_rule(
    conversation: Option<&str>,
    generation: Option<u64>,
    result: Option<(&str, u64)>,
) -> bool {
    match (conversation, generation) {
        (Some(id), Some(version)) => {
            let usable = first_message_text_matches(id, 512, true) && version > 0;
            &&& (result is Some) == usable
            &&& result is Some ==> (result->Some_0.0 == id && result->Some_0.1 == version)
        },
        _ => result is None,
    }
}

pub open spec fn reconnect_custody_rule(
    status: AgentStatus,
    stop: Option<&AgentStopReason>,
    lease: Option<&ActiveOpLease>,
    fence: u64,
    allowed: bool,
) -> bool {
    let attachment_status = status is Ready || status is Working || status is WaitingApproval;
    let current_turn = match lease {
        None => true,
        Some(held) => held.op_kind is Turn && held.phase is Executing && held.op_fence == fence,
    };
    allowed <==> (attachment_status && stop is None && current_turn)
}

}
