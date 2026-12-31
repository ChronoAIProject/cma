use cma_runtime_wire::agent::PermissionLevel;
use cma_sandbox_adapter::codex_config_policy::{
    codex_model_has_text, codex_permission_settings, codex_provider_mode, select_codex_model,
};
use vstd::prelude::*;

verus! {

pub fn check_codex_model(requested: Option<&str>, default: &str) {
    let actual = select_codex_model(requested, default);
    assert((requested is Some ==> actual@ == requested->0@) && (requested is None ==> actual@ == default@)); // checks codex_model_rule with codex_config::check_codex_model in codex_config::codex_configuration_preserves_original_permissions_and_mode
    let explicit = select_codex_model(Some("custom"), "default");
    let fallback = select_codex_model(None, "default");
    assert(explicit@ == "custom"@ && fallback@ == "default"@);
}

pub fn check_codex_model_text(text: &str) {
    let accepted = codex_model_has_text(text);
    assert(!accepted == (text@.len() == 0)); // checks codex_model_text_rule with codex_config::check_codex_model_text in codex_config::codex_configuration_preserves_original_permissions_and_mode
    let blank = codex_model_has_text("");
    let filled = codex_model_has_text("m");
    proof { reveal_strlit(""); reveal_strlit("m"); }
    assert(!blank && filled);
}

pub fn check_codex_provider_mode(own: bool, url: &str, wire: &str) {
    let mode = codex_provider_mode(own, url, wire);
    assert((mode is OwnCredential) == own && (mode is Managed) == (!own && url@.len() != 0 && wire@.len() != 0)); // checks codex_provider_mode_rule with codex_config::check_codex_provider_mode in codex_config::codex_configuration_preserves_original_permissions_and_mode
    assert((mode is MissingManagedSettings) == (!own && (url@.len() == 0 || wire@.len() == 0)));
    let own = codex_provider_mode(true, "", "");
    let reject = codex_provider_mode(false, "", "responses");
    let managed = codex_provider_mode(false, "proxy", "responses");
    proof { reveal_strlit(""); reveal_strlit("proxy"); reveal_strlit("responses"); }
    assert(own is OwnCredential && reject is MissingManagedSettings && managed is Managed);
}

pub fn check_codex_permissions(permission: PermissionLevel) {
    let actual = codex_permission_settings(permission);
    assert(permission is Guarded ==> actual.0@ == "on-request"@ && actual.1@ == "read-only"@); // checks codex_permission_settings_rule with codex_config::check_codex_permissions in codex_config::codex_configuration_preserves_original_permissions_and_mode
    assert(permission is Autonomous ==> actual.0@ == "never"@ && actual.1@ == "danger-full-access"@);
    let guarded = codex_permission_settings(PermissionLevel::Guarded);
    let autonomous = codex_permission_settings(PermissionLevel::Autonomous);
    assert(guarded.1@ == "read-only"@ && autonomous.1@ == "danger-full-access"@);
}

}
