use cma_runtime_wire::agent::{
    options_field, skills_field, AgentCloseRequest, AgentHomePlan, AgentHomeRemoveRequest,
    AgentHomeRequest, AgentLaunch, AgentOpenRequest, AgentSkill, AgentSlot, ReasoningEffort,
    RuntimeOptions,
};

verus! {

pub fn check_runtime_credential_text(credential: &cma_runtime_wire::RuntimeCredential) {
    let result = credential.expose();
    assert(result@ =~= cma_runtime_wire::runtime::credential_text(credential)); // checks credential_text_rule with check_runtime_credential_text in serde_diagnostics::runtime_credential_keeps_transparent_text_and_redacted_debug
}

pub fn check_permission_locator_text(locator: &cma_runtime_wire::PermissionLocator) {
    let result = locator.as_str();
    assert(result@ =~= cma_runtime_wire::conversation::locator_text(locator)); // checks locator_text_rule with check_permission_locator_text in serde_diagnostics::permission_locator_preserves_text_and_redacts_diagnostics
}

pub fn check_agent_slot_text(slot: &AgentSlot) {
    let text = slot.as_str();
    assert(text@ =~= slot.0@); // checks agent_slot_text with check_agent_slot_text in serde_diagnostics::retained_agent_slot_and_skill_keep_literal_bytes
}

spec fn has_domain(before: Seq<u8>, after: Seq<u8>, domain: &str) -> bool {
    after.take(before.len() as int + domain.spec_bytes().len()) =~= before + domain.spec_bytes()
}

spec fn has_slot_frame(before: Seq<u8>, after: Seq<u8>, domain: &str, slot: Seq<u8>) -> bool {
    let head = before.len() as int + domain.spec_bytes().len();
    has_domain(before, after, domain)
        && after.len() == head + 8 + slot.len()
        && after.skip(head + 8) =~= slot
}

pub fn check_agent_close_bytes(sink: &mut impl ByteSink, request: &AgentCloseRequest) {
    let ghost before = sink.written();
    request.write_sha256_input(sink);
    let ghost expected = has_slot_frame(before, sink.written(), "chrono.agent.close.request.v1\0",
        vstd::utf8::encode_utf8(request.agent_id.0@));
    assert(expected); // checks agent_close_bytes_rule with check_agent_close_bytes in agent_input::agent_request_digests_keep_literal_streams
}

pub fn different_close_slots_produce_different_inputs(
    one: &AgentCloseRequest, other: &AgentCloseRequest,
)
    requires vstd::utf8::encode_utf8(one.agent_id.0@) != vstd::utf8::encode_utf8(other.agent_id.0@),
{
    let mut first = VerifiedRecordingSink { bytes: Vec::new() };
    let mut second = VerifiedRecordingSink { bytes: Vec::new() };
    one.write_sha256_input(&mut first);
    other.write_sha256_input(&mut second);
    let ghost first_slot = vstd::utf8::encode_utf8(one.agent_id.0@);
    let ghost second_slot = vstd::utf8::encode_utf8(other.agent_id.0@);
    let ghost framing = "chrono.agent.close.request.v1\0".spec_bytes().len() as int + 8;
    assert(first.bytes@.skip(framing) =~= first_slot);
    assert(second.bytes@.skip(framing) =~= second_slot);
    assert(first.bytes@ != second.bytes@);
}

pub fn check_agent_remove_bytes(sink: &mut impl ByteSink, request: &AgentHomeRemoveRequest) {
    let ghost before = sink.written();
    request.write_sha256_input(sink);
    let ghost expected = has_slot_frame(before, sink.written(), "chrono.agent.home.remove.request.v1\0",
        vstd::utf8::encode_utf8(request.agent_id.0@));
    assert(expected); // checks agent_remove_bytes_rule with check_agent_remove_bytes in agent_input::agent_request_digests_keep_literal_streams
}

pub fn check_agent_open_bytes(sink: &mut impl ByteSink, request: &AgentOpenRequest) {
    let ghost before = sink.written();
    request.write_sha256_input(sink);
    assert(has_domain(before, sink.written(), "chrono.agent.open.request.v1\0")); // checks agent_open_bytes_rule with check_agent_open_bytes in agent_input::agent_request_digests_keep_literal_streams
}

pub fn check_agent_home_bytes(sink: &mut impl ByteSink, request: &AgentHomeRequest) {
    let ghost before = sink.written();
    request.write_sha256_input(sink);
    assert(has_domain(before, sink.written(), "chrono.agent.home.request.v1\0")); // checks agent_home_bytes_rule with check_agent_home_bytes in agent_input::agent_request_digests_keep_literal_streams
}

pub fn check_agent_plan_bytes(sink: &mut impl ByteSink, request: &AgentHomePlan) {
    let ghost before = sink.written();
    request.write_sha256_input(sink);
    assert(has_domain(before, sink.written(), "chrono.agent.home.plan.v1\0")); // checks agent_plan_bytes_rule with check_agent_plan_bytes in agent_input::agent_request_digests_keep_literal_streams
}

pub fn check_agent_options(sink: &mut impl ByteSink, options: &RuntimeOptions) {
    options_field(sink, options);
    let ghost isolation = "isolated-agent-v1".spec_bytes();
    assert(options.isolated_agent ==> sink.written().skip(sink.written().len() - isolation.len()) =~= isolation); // checks options_field_rule with check_agent_options in agent_input::agent_request_digests_keep_literal_streams
}

pub fn check_agent_skills(sink: &mut impl ByteSink) {
    let ghost before = sink.written();
    skills_field(sink, &[]);
    assert(sink.written() =~= before + Seq::new(8, |_: int| 0u8)); // checks skills_field_rule with check_agent_skills in agent_input::agent_request_digests_keep_literal_streams
}

pub fn check_reasoning_label() {
    let high = ReasoningEffort::XHigh.as_str();
    let typical = ReasoningEffort::Medium.as_str();
    assert(high.spec_bytes() == "xhigh".spec_bytes() && typical.spec_bytes() == "medium".spec_bytes()); // checks reasoning_label_rule with check_reasoning_label in agent_input::agent_request_digests_keep_literal_streams
}

pub fn check_launch_prefix(sink: &mut impl ByteSink, launch: &AgentLaunch) {
    let ghost before = sink.written();
    launch.write_sha256_prefix(sink);
    assert(has_domain(before, sink.written(), "chrono.agent.launch.v1\0")); // checks launch_prefix_rule with check_launch_prefix in agent_input::agent_request_digests_keep_literal_streams
}

pub fn check_agent_home_construction(id: String, options: RuntimeOptions, prompt: String, skills: Vec<AgentSkill>) {
    let ghost supplied = id@;
    let request = AgentHomeRequest::from_fields(id, options, prompt, skills);
    assert(request.operation_id@ =~= supplied && request.request_sha256@.len() == 0); // checks agent_home_construction with check_agent_home_construction in agent_input::agent_request_digests_keep_literal_streams
}

pub fn check_agent_open_construction(id: String, options: RuntimeOptions, resume: Option<String>) {
    let ghost supplied = id@;
    let request = AgentOpenRequest::from_fields(id, options, resume);
    assert(request.operation_id@ =~= supplied && request.request_sha256@.len() == 0); // checks agent_open_construction with check_agent_open_construction in agent_input::agent_request_digests_keep_literal_streams
}

pub fn check_agent_close_construction(id: String, slot: AgentSlot) {
    let ghost supplied = id@;
    let request = AgentCloseRequest::from_fields(id, slot);
    assert(request.operation_id@ =~= supplied && request.request_sha256@.len() == 0); // checks agent_close_construction with check_agent_close_construction in agent_input::agent_request_digests_keep_literal_streams
}

pub fn check_agent_remove_construction(id: String, slot: AgentSlot) {
    let ghost supplied = id@;
    let request = AgentHomeRemoveRequest::from_fields(id, slot);
    assert(request.operation_id@ =~= supplied && request.request_sha256@.len() == 0); // checks agent_remove_construction with check_agent_remove_construction in agent_input::agent_request_digests_keep_literal_streams
}

}
