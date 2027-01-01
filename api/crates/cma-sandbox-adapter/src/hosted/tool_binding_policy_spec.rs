use super::provider_relay_policy::provider_relay_origin_rule;
use vstd::string::StringSliceAdditionalSpecFns;
verus! {
pub open spec fn tool_prefix(kind: ToolKind) -> Seq<u8> {
    match kind { ToolKind::Access => b"cma_at_"@, ToolKind::Channel => b"cma_ct_"@ }
}

pub open spec fn lower_hex(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn credential_valid(kind: ToolKind, bytes: Seq<u8>) -> bool {
    &&& bytes.len() == 71
    &&& bytes.subrange(0, 7) == tool_prefix(kind)
    &&& forall|i:int| 7 <= i < 71 ==> lower_hex(#[trigger] bytes[i])
}

pub open spec fn tool_credential_rule(kind: ToolKind, bytes: Seq<u8>, valid: bool) -> bool {
    valid <==> credential_valid(kind, bytes)
}

pub open spec fn conversation_byte_allowed(bytes: Seq<u8>, i: int) -> bool {
    &&& bytes[i] >= 32 && bytes[i] != 127
    &&& !(bytes[i] == 194 && i + 1 < bytes.len() && 128 <= bytes[i + 1] <= 159)
}

pub open spec fn conversation_valid(bytes: Seq<u8>) -> bool {
    &&& 1 <= bytes.len() <= 512
    &&& forall|i:int| 0 <= i < bytes.len() ==> #[trigger] conversation_byte_allowed(bytes, i)
}

pub open spec fn tool_conversation_rule(bytes: Seq<u8>, valid: bool) -> bool {
    valid <==> conversation_valid(bytes)
}

pub open spec fn tool_binding_admission_rule(
    origin: RelayOrigin<'_>, kind: ToolKind, credential: Seq<u8>, fence: u64,
    digest: Option<bool>, conversation: Option<&[u8]>, result: ToolAdmission,
) -> bool {
    let ready = provider_relay_origin_rule(origin, true) && credential_valid(kind, credential) && fence > 0;
    let conversation_ok = match conversation {
        Some(value) => conversation_valid(value@),
        None => true,
    };
    &&& (result == ToolAdmission::ObserveRequestDigest <==> ready && digest is None)
    &&& (result == ToolAdmission::Allowed <==> ready && digest == Some(true) && conversation_ok)
    &&& (result == ToolAdmission::Refused <==> !ready || digest == Some(false) || (digest == Some(true) && !conversation_ok))
}

pub open spec fn tool_scope_key(scope: ToolScope<'_>) -> (Seq<char>, Seq<char>, Seq<char>, u64) {
    (scope.runtime@, scope.agent@, scope.request@, scope.fence)
}

pub open spec fn tool_scope_rule(bound: ToolScope<'_>, requested: ToolScope<'_>, valid: bool) -> bool {
    valid <==> tool_scope_key(bound) == tool_scope_key(requested)
}

pub open spec fn tool_rebind_conversation_rule(retained: Option<&str>, other: Option<&str>, conversation: Seq<u8>, valid: bool) -> bool {
    valid <==> (retained is None && other is None && conversation_valid(conversation))
}

pub open spec fn tool_retained_conversation_rule(retained: Option<&str>, current: &str, matches: bool) -> bool {
    matches <==> (retained is Some && retained->0@ == current@)
}

pub open spec fn tool_rebound_conversation_rule(prepared: Option<&str>, reopened: Option<&str>, current: &str, matches: bool) -> bool {
    matches <==> (tool_retained_conversation_rule(prepared, current, true) || tool_retained_conversation_rule(reopened, current, true))
}

#[verifier::prophetic]
pub open spec fn tool_digest_answer_unique<F: FnOnce() -> bool>(answer: F) -> bool {
    !(answer.ensures((), true) && answer.ensures((), false))
}

#[verifier::prophetic]
pub open spec fn tool_binding_authorized_rule<F: FnOnce() -> bool>(
    origin: RelayOrigin<'_>, kind: ToolKind, credential: Seq<u8>, fence: u64,
    conversation: Option<&[u8]>, request_matches: F, valid: bool,
) -> bool {
    let ready = provider_relay_origin_rule(origin, true) && credential_valid(kind, credential) && fence > 0;
    if !ready {
        !valid
    } else {
        let conversation_ok = match conversation { None => true, Some(value) => conversation_valid(value@) };
        (request_matches.ensures((), true) && valid == conversation_ok)
            || (request_matches.ensures((), false) && !valid)
    }
}

pub open spec fn numbered_access_scope_rule(
    operation: &str, effect: &str, assigned_slot: &str, requested_slot: &str,
    retained: Option<&str>, requested: Option<&str>,
) -> bool {
    operation@ == effect@
        && cma_runtime_wire::provider_finality::provider_finality_digest_rule(effect.spec_bytes())
        && assigned_slot@ == requested_slot@
        && match (retained, requested) {
            (None, None) => true,
            (Some(retained), Some(requested)) => retained@ == requested@,
            _ => false,
        }
}

#[verifier::prophetic]
pub open spec fn numbered_access_authority_rule<F: FnOnce() -> bool>(
    operation: &str, effect: &str, assigned_slot: &str, requested_slot: &str,
    retained: Option<&str>, requested: Option<&str>, request_matches: F, valid: bool,
) -> bool {
    if numbered_access_scope_rule(operation, effect, assigned_slot, requested_slot, retained, requested) {
        request_matches.ensures((), valid)
    } else {
        !valid
    }
}

pub open spec fn numbered_access_resume_rule(requested: Option<&str>, retained: Option<&str>, reopened: Option<&str>, valid: bool) -> bool {
    valid <==> (requested is None || tool_retained_conversation_rule(retained, requested->0, true)
        || tool_retained_conversation_rule(reopened, requested->0, true))
}

pub open spec fn numbered_access_startup_rule(facts: NumberedStartupFacts, plan: NumberedStartupPlan) -> bool {
    use NumberedStartupFacts::*;
    use NumberedStartupPlan::*;
    plan == match facts {
        SuppliedTool(supplied) => if supplied { Refuse } else { Continue },
        SourceAndAttachment { source, attachment } => if source && attachment { Continue } else { Skip },
        MatchingAuthority(matches) | Provenance(matches) | MatchingConversation(matches) =>
            if matches { Continue } else { Refuse },
        OwnCredential(own) => if own { Skip } else { Continue },
        Binding(found) => if found { Continue } else { Skip },
    }
}
}
