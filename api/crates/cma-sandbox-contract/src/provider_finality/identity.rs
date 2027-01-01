//! Exact original provision identity used before releasing retained Runtime state.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("identity_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProvisionIdentity<'a> {
    pub scope: &'a str,
    pub namespace: &'a str,
    pub name: &'a str,
    pub uid: &'a str,
    pub generation: i64,
    pub binding_resource_version: &'a str,
    pub identity_sha256: &'a str,
    pub operation_id: &'a str,
    pub request_sha256: &'a str,
    pub provider_response_sha256: &'a str,
    pub handle: &'a str,
    pub pre_dispatch_list_version: &'a str,
}

// Rule — The returned provision receipt must retain all twelve original fields.
#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures exact == provision_identity_rule(expected, observed)))]
pub fn same_provision_identity(
    expected: ProvisionIdentity<'_>,
    observed: ProvisionIdentity<'_>,
) -> bool {
    expected.scope == observed.scope
        && expected.namespace == observed.namespace
        && expected.name == observed.name
        && expected.uid == observed.uid
        && expected.generation == observed.generation
        && expected.binding_resource_version == observed.binding_resource_version
        && expected.identity_sha256 == observed.identity_sha256
        && expected.operation_id == observed.operation_id
        && expected.request_sha256 == observed.request_sha256
        && expected.provider_response_sha256 == observed.provider_response_sha256
        && expected.handle == observed.handle
        && expected.pre_dispatch_list_version == observed.pre_dispatch_list_version
}
