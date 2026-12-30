use cma_sandbox_ops::runtime_mapping_rules::*;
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

}
