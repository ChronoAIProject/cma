verus! {

pub open spec fn endpoint_scalar(scalar: char) -> bool {
    let code = scalar as u32;
    !scalar.is_whitespace() && !(code <= 31 || 127 <= code <= 159)
}

pub open spec fn tool_endpoint_rule(value: Seq<char>, result: bool) -> bool {
    result <==> {
        &&& 0 < vstd::utf8::encode_utf8(value).len() <= 4096
        &&& forall |i: int| 0 <= i < value.len() ==> endpoint_scalar(#[trigger] value[i])
    }
}

}
