use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn endpoint_control(scalar: char) -> bool {
    (scalar as u32) < 32 || 127 <= (scalar as u32) < 160
}

pub open spec fn binding_tool_endpoint_valid(endpoint: &str) -> bool {
    &&& 1 <= endpoint.spec_bytes().len() <= 4096
    &&& forall |index: int| 0 <= index < endpoint@.len()
        ==> !(#[trigger] endpoint@[index]).is_whitespace() && !endpoint_control(endpoint@[index])
}

pub open spec fn binding_tool_endpoint_result(endpoint: Option<&str>, valid: bool) -> bool {
    if let Some(text) = endpoint {
        valid == binding_tool_endpoint_valid(text)
    } else {
        valid == endpoint.is_none()
    }
}

}
