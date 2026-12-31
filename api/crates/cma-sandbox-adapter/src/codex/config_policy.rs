use cma_runtime_wire::agent::PermissionLevel;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("config_policy_spec.rs");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CodexProviderMode {
    OwnCredential,
    Managed,
    MissingManagedSettings,
}

#[cfg_attr(verus_keep_ghost, verus_spec(model => ensures codex_model_rule(requested, default, model)))]
pub fn select_codex_model<'a>(requested: Option<&'a str>, default: &'a str) -> &'a str {
    match requested {
        Some(model) => model,
        None => default,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures codex_model_text_rule(trimmed, valid)))]
pub fn codex_model_has_text(trimmed: &str) -> bool {
    !trimmed.is_empty()
}

#[cfg_attr(verus_keep_ghost, verus_spec(mode => ensures codex_provider_mode_rule(
    own_credential, trimmed_base_url, trimmed_wire_api, mode,
)))]
pub fn codex_provider_mode(
    own_credential: bool,
    trimmed_base_url: &str,
    trimmed_wire_api: &str,
) -> CodexProviderMode {
    if own_credential {
        CodexProviderMode::OwnCredential
    } else if trimmed_base_url.is_empty() || trimmed_wire_api.is_empty() {
        CodexProviderMode::MissingManagedSettings
    } else {
        CodexProviderMode::Managed
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(settings => ensures codex_permission_settings_rule(permission, settings)))]
pub fn codex_permission_settings(permission: PermissionLevel) -> (&'static str, &'static str) {
    match permission {
        PermissionLevel::Guarded => ("on-request", "read-only"),
        PermissionLevel::Autonomous => ("never", "danger-full-access"),
    }
}
