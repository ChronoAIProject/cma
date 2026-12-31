verus! {

pub open spec fn codex_model_rule(requested: Option<&str>, default: &str, model: &str) -> bool {
    model@ == match requested { Some(requested) => requested@, None => default@ }
}

pub open spec fn codex_model_text_rule(trimmed: &str, valid: bool) -> bool {
    valid == (trimmed@.len() > 0)
}

pub open spec fn codex_provider_mode_rule(
    own_credential: bool, trimmed_base_url: &str, trimmed_wire_api: &str, mode: CodexProviderMode,
) -> bool {
    let configured = trimmed_base_url@.len() > 0 && trimmed_wire_api@.len() > 0;
    &&& (mode is OwnCredential) == own_credential
    &&& (mode is Managed) == (!own_credential && configured)
    &&& (mode is MissingManagedSettings) == (!own_credential && !configured)
}

pub open spec fn codex_permission_settings_rule(permission: PermissionLevel, settings: (&str, &str)) -> bool {
    match permission {
        PermissionLevel::Guarded => settings.0@ == "on-request"@ && settings.1@ == "read-only"@,
        PermissionLevel::Autonomous => settings.0@ == "never"@ && settings.1@ == "danger-full-access"@,
    }
}

}
