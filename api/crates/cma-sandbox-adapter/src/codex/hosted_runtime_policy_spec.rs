verus! {

pub open spec fn codex_hosted_open_rule(
    permission: PermissionLevel,
    own_credential: bool,
    settings: (&str, bool),
) -> bool {
    settings.1 == own_credential
        && (permission is Guarded ==> settings.0@ == "read-only"@)
        && (permission is Autonomous ==> settings.0@ == "agent-full-access"@)
}

}
