use cma_sandbox_adapter::tool_binding_policy::*;
use vstd::prelude::*;
use cma_sandbox_adapter::provider_relay_policy::RelayOrigin;

verus! {

#[verifier::prophetic]
/// The same inputs have one answer.
proof fn tool_binding_authorized_has_one_answer<Call5: FnOnce() -> bool>(
    origin: RelayOrigin<'_>, kind: ToolKind, credential: &[u8], fence: u64, conversation: Option<&[u8]>, request_matches: Call5, one: bool, other: bool,
)
    requires
        tool_binding_admission_rule(origin, kind, credential@, fence, None, conversation, ToolAdmission::ObserveRequestDigest)
        ==> request_matches.requires(()) && tool_digest_answer_unique(request_matches),
        tool_binding_authorized_rule(origin, kind, credential@, fence, conversation, request_matches, one),
        tool_binding_authorized_rule(origin, kind, credential@, fence, conversation, request_matches, other),
    ensures
        one == other,
{
}

#[verifier::prophetic]
/// The same inputs have one answer.
proof fn numbered_access_authority_has_one_answer<Call6: FnOnce() -> bool>(
    operation: &str, effect: &str, assigned_slot: &str, requested_slot: &str, retained: Option<&str>, requested: Option<&str>, request_matches: Call6, one: bool, other: bool,
)
    requires
        numbered_access_scope_rule(operation, effect, assigned_slot, requested_slot, retained, requested)
        ==> request_matches.requires(()) && tool_digest_answer_unique(request_matches),
        numbered_access_authority_rule(operation, effect, assigned_slot, requested_slot, retained, requested, request_matches, one),
        numbered_access_authority_rule(operation, effect, assigned_slot, requested_slot, retained, requested, request_matches, other),
    ensures
        one == other,
{
}

}
