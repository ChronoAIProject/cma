use cma_sandbox_adapter::provider_relay_policy::RelayOrigin;
use cma_sandbox_adapter::tool_binding_policy::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub fn check_tool_credential(value: &[u8])
    requires credential_valid(ToolKind::Access, value@),
        value@.subrange(0, 7) != tool_prefix(ToolKind::Channel),
{
    let exact = tool_credential(ToolKind::Access, value);
    let foreign = tool_credential(ToolKind::Channel, value);
    assert(exact && !foreign); // checks tool_credential_rule with check_tool_credential in tool_binding_policy::tool_binding_checks_the_original_inputs
}

pub fn check_tool_conversation(ordinary: &[u8], control: &[u8])
    requires ordinary@.len() == 1, ordinary@[0] == 120,
        control@.len() == 1, control@[0] == 127,
{
    let exact = tool_conversation(ordinary);
    let invalid = tool_conversation(control);
    assert forall|i: int| 0 <= i < ordinary@.len() implies #[trigger] conversation_byte_allowed(ordinary@, i) by {}
    assert(!conversation_byte_allowed(control@, 0));
    assert(exact && !invalid); // checks tool_conversation_rule with check_tool_conversation in tool_binding_policy::tool_binding_checks_the_original_inputs
}

pub fn check_tool_binding_admission(origin: RelayOrigin<'_>, other: RelayOrigin<'_>, value: &[u8])
    requires credential_valid(ToolKind::Access, value@),
        cma_sandbox_adapter::provider_relay_policy::provider_relay_origin_rule(origin, true),
        cma_sandbox_adapter::provider_relay_policy::provider_relay_origin_rule(other, true),
{
    let pending = tool_binding_admission(origin, ToolKind::Access, value, 1, None, None);
    let rejected = tool_binding_admission(other, ToolKind::Access, value, 1, Some(false), None);
    assert(pending == ToolAdmission::ObserveRequestDigest && rejected == ToolAdmission::Refused); // checks tool_binding_admission_rule with check_tool_binding_admission in tool_binding_policy::tool_binding_checks_the_original_inputs
}

pub fn check_tool_scope() {
    let exact = tool_scope_matches(ToolScope { runtime: "r", agent: "a", request: "q", fence: 5 },
        ToolScope { runtime: "r", agent: "a", request: "q", fence: 5 });
    let prior = tool_scope_matches(ToolScope { runtime: "r", agent: "a", request: "q", fence: 4 },
        ToolScope { runtime: "r", agent: "a", request: "q", fence: 5 });
    assert(exact && !prior); // checks tool_scope_rule with check_tool_scope in tool_binding_policy::tool_binding_checks_the_original_inputs
}

pub fn check_tool_rebind_conversation(conversation: &[u8])
    requires conversation@.len() == 1, conversation@[0] == 120,
{
    let exact = tool_rebind_conversation(None, None, conversation);
    let prior = tool_rebind_conversation(None, Some("other"), conversation);
    assert forall|i: int| 0 <= i < conversation@.len() implies #[trigger] conversation_byte_allowed(conversation@, i) by {}
    assert(exact && !prior); // checks tool_rebind_conversation_rule with check_tool_rebind_conversation in tool_binding_policy::tool_binding_checks_the_original_inputs
}

pub fn check_tool_retained_conversation() {
    let same = tool_retained_conversation_matches(Some("owned"), "owned");
    let foreign = tool_retained_conversation_matches(Some("owned"), "other");
    let absent = tool_retained_conversation_matches(None, "owned");
    assert(same && !foreign && !absent); // checks tool_retained_conversation_rule with check_tool_retained_conversation in tool_binding_policy::tool_conversation_matching_preserves_retained_authority
}

pub fn check_tool_rebound_conversation() {
    let prepared = tool_rebound_conversation_matches(Some("owned"), None, "owned");
    let reopened = tool_rebound_conversation_matches(None, Some("owned"), "owned");
    let foreign = tool_rebound_conversation_matches(Some("owned"), Some("reopened"), "other");
    assert(prepared && reopened && !foreign); // checks tool_rebound_conversation_rule with check_tool_rebound_conversation in tool_binding_policy::tool_conversation_matching_preserves_retained_authority
}

pub fn check_tool_binding_authorized(origin: RelayOrigin<'_>, value: &[u8])
    requires credential_valid(ToolKind::Access, value@),
        cma_sandbox_adapter::provider_relay_policy::provider_relay_origin_rule(origin, true),
{
    let foreign = || -> (same: bool) ensures !same { false };
    let rejected = tool_binding_authorized(origin, ToolKind::Access, value, 7, None, foreign);
    assert(!rejected); // checks tool_binding_authorized_rule with check_tool_binding_authorized in tool_binding_policy::numbered_access_preserves_effect_scope_and_lazy_digest
}

pub fn check_numbered_access_authority(effect: &str)
    requires cma_runtime_wire::provider_finality::provider_finality_digest_rule(effect.spec_bytes()),
{
    let exact = || -> (same: bool) ensures same { true };
    let valid = numbered_access_authority(effect, effect, "slot", "slot", None, None, exact);
    let foreign = numbered_access_authority(effect, effect, "slot", "foreign", None, None, exact);
    assert("slot"@ != "foreign"@) by (compute);
    assert(valid && !foreign); // checks numbered_access_authority_rule with check_numbered_access_authority in tool_binding_policy::numbered_access_preserves_effect_scope_and_lazy_digest
}

pub fn check_numbered_access_resume() {
    let absent = numbered_access_resume_allowed(None, None, None);
    let retained = numbered_access_resume_allowed(Some("a"), Some("a"), None);
    let reopened = numbered_access_resume_allowed(Some("b"), Some("a"), Some("b"));
    let foreign = numbered_access_resume_allowed(Some("c"), Some("a"), Some("b"));
    assert("c"@ != "a"@ && "c"@ != "b"@) by (compute);
    assert(absent && retained && reopened && !foreign); // checks numbered_access_resume_rule with check_numbered_access_resume in tool_binding_policy::numbered_access_preserves_effect_scope_and_lazy_digest
}

pub fn check_numbered_access_startup() {
    use NumberedStartupFacts::*;
    use NumberedStartupPlan::*;
    let supplied = numbered_access_startup_admission(SuppliedTool(true));
    let missing_source = numbered_access_startup_admission(SourceAndAttachment { source: false, attachment: true });
    let owned = numbered_access_startup_admission(OwnCredential(true));
    let stale = numbered_access_startup_admission(MatchingConversation(false));
    let resolved = numbered_access_startup_admission(Binding(true));
    assert(supplied == Refuse && missing_source == Skip && owned == Skip && stale == Refuse && resolved == Continue); // checks numbered_access_startup_rule with check_numbered_access_startup in tool_binding_policy::numbered_startup_refuses_forged_or_stale_authority
}
}
