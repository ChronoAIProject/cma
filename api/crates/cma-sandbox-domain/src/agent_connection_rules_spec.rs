use crate::first_message_shape::first_message_text_matches;
use crate::lease::lease_facts;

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
        Some(held) => {
            let f = lease_facts(held);
            f.1 is Turn && f.7 is Executing && f.2 == fence
        },
    };
    allowed <==> (attachment_status && stop is None && current_turn)
}

}
