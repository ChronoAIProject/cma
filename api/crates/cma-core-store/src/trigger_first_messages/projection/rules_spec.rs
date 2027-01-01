verus! {

pub open spec fn undispatched_message_rule(has_ended: bool, was_dispatched: bool, is_first: bool, closes: bool) -> bool {
    closes <==> has_ended && is_first && !was_dispatched
}

pub open spec fn undispatched_state_rule(state: FirstMessageDelivery, waits: bool) -> bool {
    waits <==> state is Queued
}

} // verus!
