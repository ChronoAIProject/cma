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

pub open spec fn replay_principal_text(principal: Option<&str>, accepted: bool) -> bool {
    match principal {
        None => accepted,
        Some(value) => {
            let bytes = value.spec_bytes().len();
            let clean = forall|i: int| 0 <= i < value@.len() ==>
                !control_scalar(value@[i]) && !value@[i].is_whitespace();
            &&& accepted ==> 0 < bytes <= 256 && clean
            &&& 0 < bytes <= 256 && clean ==> accepted
        },
    }
}

}
