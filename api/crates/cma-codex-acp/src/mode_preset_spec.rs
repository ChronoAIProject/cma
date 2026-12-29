verus! {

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
