use cma_sandbox_ops::runtime_mapping_rules::*;
use cma_runtime_wire::agent::{PermissionLevel as RuntimePermission, ReasoningEffort};
use cma_sandbox_domain::profiles::{ModelAccess as ProfileModelAccess, PermissionLevel as ProfilePermission, ThinkingEffort};
use vstd::prelude::*;

verus! {

pub fn check_runtime_image_source_rule(custom: &str, pool: &str) {
    let pinned = image_source(Some(custom), Some(pool));
    assert(pinned == ImageSource::Custom(custom));
    let reserved = image_source(None, Some(pool));
    assert(reserved == ImageSource::NativePool(pool)); // checks runtime_image_source_rule with runtime_mapping_rules_client::check_runtime_image_source_rule in runtime_mapping::native_and_retained_images_follow_the_exact_authority_order
    let detached = image_source(None, None);
    assert(detached == ImageSource::RetainedClaim);
}

pub fn check_runtime_materialized_image_rule() {
    proof { reveal_strlit("pool"); reveal_strlit("claim"); reveal_strlit("custom"); reveal_strlit("held"); }
    let pinned = materialized_image(Some("custom"), Some("pool"), Some("claim"), Some("held"));
    assert(pinned.is_some() && pinned.unwrap()@ == "custom"@);
    let pool = materialized_image(None, Some("pool"), Some("claim"), None);
    assert(pool.is_some() && pool.unwrap()@ == "pool"@); // checks runtime_materialized_image_rule with runtime_mapping_rules_client::check_runtime_materialized_image_rule in runtime_mapping::native_and_retained_images_follow_the_exact_authority_order
    let held = materialized_image(None, None, Some("claim"), Some("held"));
    assert(held.is_some() && held.unwrap()@ == "held"@);
    let missing = materialized_image(None, None, None, Some("held"));
    assert(missing.is_none());
}

pub fn check_runtime_tool_endpoint_rule(endpoint: &str) {
    let binding = tool_endpoint(CredentialSource::Binding(Some(endpoint)));
    assert(binding == Some(endpoint)); // checks runtime_tool_endpoint_rule with runtime_mapping_rules_client::check_runtime_tool_endpoint_rule in runtime_mapping::tool_endpoint_comes_only_from_the_credential_binding
    let no_endpoint = tool_endpoint(CredentialSource::Binding(None));
    assert(no_endpoint.is_none());
    let managed = tool_endpoint(CredentialSource::Managed);
    assert(managed.is_none());
    let provided = tool_endpoint(CredentialSource::Provided);
    assert(provided.is_none());
    let connection = tool_endpoint(CredentialSource::ManagedConnection);
    assert(connection.is_none());
}

pub fn check_runtime_own_credentials_rule() {
    let own = own_credentials(ModelAccess::OwnCredentials);
    assert(own);
    let managed = own_credentials(ModelAccess::ChronoaiManaged);
    assert(!managed); // checks runtime_own_credentials_rule with runtime_mapping_rules_client::check_runtime_own_credentials_rule in runtime_mapping::environment_uses_the_profile_credential_mode
}

pub fn check_runtime_profile_options_rule() {
    let high = profile_options(ThinkingEffort::XHigh, ProfilePermission::Guarded, ProfileModelAccess::OwnCredentials);
    assert(high == (ReasoningEffort::XHigh, RuntimePermission::Guarded, true)); // checks runtime_profile_options_rule with runtime_mapping_rules_client::check_runtime_profile_options_rule in public_profile_runtime_mapping_preserves_agent_options
    let low = profile_options(ThinkingEffort::Low, ProfilePermission::Autonomous, ProfileModelAccess::ChronoaiManaged);
    assert(low == (ReasoningEffort::Low, RuntimePermission::Autonomous, false));
}
}
