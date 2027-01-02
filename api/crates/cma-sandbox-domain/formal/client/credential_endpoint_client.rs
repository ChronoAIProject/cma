use cma_sandbox_domain::credential_endpoint::{valid_binding_tool_endpoint, endpoint_control};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_binding_tool_endpoint(text: &str) {
    let absent = valid_binding_tool_endpoint(None);
    let present = valid_binding_tool_endpoint(Some(text));
    let ghost expected = 1 <= text.spec_bytes().len() <= 4096
        && forall |i: int| 0 <= i < text@.len() ==> !(#[trigger] text@[i]).is_whitespace() && !endpoint_control(text@[i]);
    assert(absent && present == expected); // checks binding_tool_endpoint_result with credential_endpoint_client::check_binding_tool_endpoint in credential_endpoint_cases::binding_endpoint_rejects_unicode_whitespace_and_late_control
}

}
