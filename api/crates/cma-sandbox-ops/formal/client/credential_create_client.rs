use cma_sandbox_ops::credential_create::rules::{credential_create_route, CreateCredentialRoute};
use cma_sandbox_ops::credential_material_rules::CredentialSourceIdentity;
use vstd::prelude::*;

verus! {
pub fn check_credential_create_route_rule(generation: u64) {
    let supplied = credential_create_route(CredentialSourceIdentity::Provided { digest: "fixture" }, Some(generation), generation);
    assert(supplied == CreateCredentialRoute::Read(generation)); // checks credential_create_route_rule with credential_create_client::check_credential_create_route_rule in credential_material::create_credential_uses_exact_custody_or_first_mint
    let binding = credential_create_route(CredentialSourceIdentity::Binding { id: "connection", endpoint: None }, None, 9);
    assert(binding == CreateCredentialRoute::Read(9));
    let first = credential_create_route(CredentialSourceIdentity::Managed, None, 0);
    assert(first == CreateCredentialRoute::Mint(1));
    let pending = credential_create_route(CredentialSourceIdentity::Managed, Some(1), 0);
    assert(pending == CreateCredentialRoute::Refuse);
    let later = credential_create_route(CredentialSourceIdentity::Managed, None, 1);
    assert(later == CreateCredentialRoute::Refuse);
}
}
