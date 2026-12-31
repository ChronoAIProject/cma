use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn terminal_status(status: AgentResponseStatus, terminal: bool) -> bool {
    terminal == (status is Completed || status is Failed || status is Cancelled)
}

pub open spec fn selected_scope<Legacy, Principal>(
    replay_principal: &Option<String>,
    legacy: &Legacy,
    principal: &Principal,
    selected: ScopeInput<'_, Legacy, Principal>,
) -> bool {
    &&& (replay_principal is None) ==> selected == ScopeInput::Legacy(legacy)
    &&& (replay_principal is Some) ==> selected == ScopeInput::Principal(principal)
}

pub open spec fn replay_principal_length(bytes: usize, allowed: bool) -> bool {
    allowed == (1 <= bytes && bytes <= 256)
}

pub open spec fn operation_scope_fields<Agent, Kind>(
    authority: &String,
    principal: &Option<String>,
    agent: &Agent,
    kind: Kind,
    pair: (LegacyOperationScope<'_, Agent, Kind>, ReplayOperationScope<'_, Agent, Kind>),
) -> bool {
    &&& pair.0 == (authority, agent, kind)
    &&& pair.1.0@ == "replay-principal-v1"@
    &&& pair.1.1 == principal
    &&& pair.1.2 == agent
    &&& pair.1.3 == kind
}

pub open spec fn control_scalar(value: char) -> bool {
    let code = value as u32;
    code < 32 || (127 <= code && code < 160)
}

pub open spec fn replay_text_prefix(text: Seq<char>, rest: Seq<char>) -> bool {
    let consumed = text.len() - rest.len();
    &&& consumed >= 0
    &&& rest =~= text.skip(consumed)
    &&& forall|i: int| 0 <= i < consumed ==> !control_scalar(text[i]) && !text[i].is_whitespace()
}

pub open spec fn replay_namespace_allowed(text: Seq<char>, bytes: nat) -> bool {
    &&& 0 < bytes <= 256
    &&& forall|i: int| 0 <= i < text.len() ==> !control_scalar(text[i]) && !text[i].is_whitespace()
}

pub open spec fn replay_principal_text(principal: Option<&str>, accepted: bool) -> bool {
    accepted == match principal {
        None => true,
        Some(value) => replay_namespace_allowed(value@, value.spec_bytes().len()),
    }
}

pub open spec fn replay_revision_result(revision: &AgentAuthorizationRevision, accepted: bool) -> bool {
    accepted == match revision.replay_principal {
        None => true,
        Some(value) => replay_namespace_allowed(value@, vstd::utf8::encode_utf8(value@).len()),
    }
}

pub open spec fn first_message_origin_rule(
    actor: &ResourceActor,
    source: AgentSourceKind,
    result: bool,
) -> bool {
    &&& actor is Trigger ==> result
    &&& source is Trigger || source is Onboarding ==> result
    &&& result ==> actor is Trigger || source is Trigger || source is Onboarding
}

}
