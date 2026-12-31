verus! {

pub open spec fn runtime_loss_disposition_rule(
    retained_home: bool, status: AgentStatus, stop_requested: bool,
    has_conversation: bool, result: RuntimeLossDisposition,
) -> bool {
    let pending = status is Starting || status is Stopping || stop_requested;
    match result {
        RuntimeLossDisposition::PreservePending => retained_home && pending,
        RuntimeLossDisposition::PauseConversation => retained_home && !pending && has_conversation,
        RuntimeLossDisposition::Stop => !retained_home || (!pending && !has_conversation),
    }
}

}
