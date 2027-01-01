use cma_sandbox_contract::provider_finality::{provider_handle_matches, same_provision_identity, ProvisionIdentity};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_provision_identity(expected: ProvisionIdentity<'_>, observed: ProvisionIdentity<'_>) {
    let ghost same =
        expected.scope@ == observed.scope@
        && expected.namespace@ == observed.namespace@
        && expected.name@ == observed.name@
        && expected.uid@ == observed.uid@
        && expected.generation == observed.generation
        && expected.binding_resource_version@ == observed.binding_resource_version@
        && expected.identity_sha256@ == observed.identity_sha256@
        && expected.operation_id@ == observed.operation_id@
        && expected.request_sha256@ == observed.request_sha256@
        && expected.provider_response_sha256@ == observed.provider_response_sha256@
        && expected.handle@ == observed.handle@
        && expected.pre_dispatch_list_version@ == observed.pre_dispatch_list_version@;
    let exact = same_provision_identity(expected, observed);
    assert(exact == same); // checks provision_identity_rule with provider_finality_client::check_provision_identity in provider_finality::provision_identity_compares_every_typed_field
}

pub fn check_provider_handle_matches(handle: &str, name: &str, uid: &str)
    requires
        handle.spec_bytes() == seq![97u8, 103, 101, 110, 116, 45, 115, 97, 110, 100, 98, 111, 120, 58, 97, 58, 98],
        name.spec_bytes() == seq![97u8],
        uid.spec_bytes() == seq![98u8],
{
    let valid = provider_handle_matches(handle, name, uid);
    assert(valid); // checks provider_handle_matches_rule as provider_handle_matches with provider_finality_client::check_provider_handle_matches in provider_finality::provision_handle_matches_exact_incarnation
}

pub fn check_plain_and_empty_uid(name: &str, handle: &str) {
    proof {
        reveal_strlit("");
    }
    let direct = provider_handle_matches(name, name, "");
    assert(direct);
    let result = provider_handle_matches(handle, name, "");
    assert(result == (handle@ == name@));
}

}
