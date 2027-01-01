use cma_sandbox_contract::provider_finality::provider_handle_matches;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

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
