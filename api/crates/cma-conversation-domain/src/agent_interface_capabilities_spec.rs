verus! {

pub open spec fn agent_interface_capabilities_rule(
    schema_version: u16,
    conversation: bool,
    steer: bool,
    interrupt: bool,
    result: AgentInterfaceCapabilities,
) -> bool {
    &&& result.schema_versions@ == seq![schema_version]
    &&& result.text_input == conversation
    &&& result.tool_events == conversation
    &&& result.approval_control == conversation
    &&& result.busy_message_queue == conversation
    &&& (result.steer <==> (conversation && steer))
    &&& (result.interrupt <==> (conversation && interrupt))
    &&& result.durable_event_replay && !result.durable_text_deltas && !result.attachment_input
}

} // verus!
