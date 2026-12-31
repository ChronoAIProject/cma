use cma_conversation_domain::agent_interface_capabilities::project_agent_interface_capabilities;

verus! {

pub fn check_agent_interface_capabilities(version: u16, conversation: bool, steer: bool, interrupt: bool) {
    let reported = project_agent_interface_capabilities(version, conversation, steer, interrupt);
    let both_controls = project_agent_interface_capabilities(7, true, true, true);
    let no_conversation = project_agent_interface_capabilities(1, false, true, true);
    let only_steer = project_agent_interface_capabilities(1, true, true, false);
    let only_interrupt = project_agent_interface_capabilities(1, true, false, true);
    let ghost common_flags = reported.text_input == conversation
        && reported.approval_control == conversation && reported.tool_events == conversation
        && reported.busy_message_queue == conversation;
    let ghost exact_controls = reported.steer == (conversation && steer)
        && reported.interrupt == (conversation && interrupt)
        && both_controls.steer && both_controls.interrupt
        && !no_conversation.steer && !no_conversation.interrupt
        && only_steer.steer && !only_steer.interrupt && !only_interrupt.steer && only_interrupt.interrupt;
    let ghost fixed_fields = reported.schema_versions@ == seq![version]
        && both_controls.schema_versions@ == seq![7u16]
        && reported.durable_event_replay && !reported.attachment_input && !reported.durable_text_deltas;
    assert(common_flags && exact_controls && fixed_fields); // checks agent_interface_capabilities_rule with check_agent_interface_capabilities in agent_interface_capabilities::capability_advertisements_require_the_exact_runtime_grants
}

} // verus!
