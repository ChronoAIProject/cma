verus! {

pub open spec fn mode_id_rule(id: &str, result: Option<ModePreset>) -> bool {
    &&& (id@ == "read-only"@ <==> result == Some(ModePreset::ReadOnly))
    &&& (id@ == "auto"@ <==> result == Some(ModePreset::Auto))
    &&& (id@ == "full-access"@ <==> result == Some(ModePreset::FullAccess))
    &&& (id@ == "agent-full-access"@ <==> result == Some(ModePreset::AgentFullAccess))
}

pub open spec fn mode_id_format_rule(mode: ModePreset, result: &str) -> bool {
    mode_id_rule(result, Some(mode))
}

pub open spec fn default_mode_rule(approval: &str, sandbox: &str, result: ModePreset) -> bool {
    let readonly = sandbox@ == "readOnly"@ || sandbox@ == "read-only"@;
    let unrestricted = sandbox@ == "dangerFullAccess"@ || sandbox@ == "danger-full-access"@;
    let agent_mode = unrestricted && approval@ == "never"@;
    let full_access = unrestricted && approval@ == "on-failure"@;
    &&& (result is ReadOnly <==> readonly)
    &&& (result is FullAccess <==> full_access)
    &&& (result is AgentFullAccess <==> agent_mode)
    &&& (result is Auto <==> !(readonly || full_access || agent_mode))
}

pub open spec fn approval_policy_rule(mode: ModePreset, result: &str) -> bool {
    &&& (result@ == "on-request"@ <==> mode is ReadOnly || mode is Auto)
    &&& (result@ == "on-failure"@ <==> mode is FullAccess)
    &&& (result@ == "never"@ <==> mode is AgentFullAccess)
}

pub open spec fn sandbox_mode_rule(mode: ModePreset, result: &str) -> bool {
    &&& (result@ == "read-only"@ <==> mode is ReadOnly)
    &&& (result@ == "workspace-write"@ <==> mode is Auto)
    &&& (result@ == "danger-full-access"@ <==> mode is FullAccess || mode is AgentFullAccess)
}

}
