use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn provider_tool_target_rule(
    query: bool,
    scheme: bool,
    authority: bool,
    content_encoding: bool,
    allowed: bool,
) -> bool {
    allowed == (!query && !scheme && !authority && !content_encoding)
}

pub open spec fn provider_tool_setup_rule(
    version: &str,
    method: &str,
    result: Option<bool>,
) -> bool {
    let supported_version = version@ == "2.0"@;
    let setup_methods = set!["initialize"@, "ping"@, "tools/list"@, "notifications/initialized"@];
    let invocation = method@ == "tools/call"@;
    match result {
        Some(true) => supported_version && setup_methods.contains(method@),
        Some(false) => supported_version && invocation,
        None => !supported_version || (!setup_methods.contains(method@) && !invocation),
    }
}

pub open spec fn provider_tool_capability_rule(value: &str, result: Option<&str>) -> bool {
    let prefix = seq![b'B', b'e', b'a', b'r', b'e', b'r', b' '];
    let bytes = value.spec_bytes();
    let suffix = bytes.skip(7);
    let capability = vstd::utf8::decode_utf8(suffix);
    let admitted = prefix.is_prefix_of(bytes) && bytes.len() == 143
        && forall |i: int| 0 <= i < capability.len() ==> !(#[trigger] capability[i]).is_whitespace();
    match result {
        Some(text) => admitted && text.spec_bytes() == suffix,
        None => !admitted,
    }
}

pub open spec fn provider_tool_response_head_rule(
    status: u16,
    encoding: Option<&[u8]>,
    allowed: bool,
) -> bool {
    allowed == ((status < 300 || status >= 400) && match encoding {
        None => true,
        Some(bytes) => bytes@ == seq![b'i', b'd', b'e', b'n', b't', b'i', b't', b'y'],
    })
}

pub open spec fn provider_tool_response_chunk_rule(received: usize, chunk: usize, fits: bool) -> bool {
    fits == (chunk == 0 || received as int + chunk as int <= 4_194_304)
}

pub open spec fn provider_tool_credential_bytes_rule(
    bytes: Seq<u8>,
    credential: Seq<u8>,
    found: bool,
) -> bool {
    found == (credential.len() > 0 && exists |i: int| 0 <= i
        && i + credential.len() <= bytes.len()
        && #[trigger] bytes.subrange(i, i + credential.len() as int) == credential)
}

pub open spec fn provider_tool_media_byte(observed: u8, lower: u8) -> bool {
    observed == lower || (b'A' <= observed <= b'Z' && observed as int + 32 == lower as int)
}

pub open spec fn provider_tool_json_bytes() -> Seq<u8> {
    seq![b'a', b'p', b'p', b'l', b'i', b'c', b'a', b't',
        b'i', b'o', b'n', b'/', b'j', b's', b'o', b'n']
}

pub open spec fn provider_tool_json_media_rule(token: Seq<u8>, allowed: bool) -> bool {
    let json = provider_tool_json_bytes();
    allowed == (token.len() == json.len() &&
        forall |i: int| 0 <= i < json.len() ==> provider_tool_media_byte(#[trigger] token[i], json[i]))
}

pub open spec fn provider_tool_single_header_rule<T, U>(
    first: &Option<T>,
    second: &Option<U>,
    result: &Result<Option<T>, ()>,
) -> bool {
    match result {
        Ok(retained) => second is None && retained == first,
        Err(()) => second is Some,
    }
}

pub open spec fn provider_tool_body_rule<T, ReadError, TimeoutError>(
    observed: &Result<Result<T, ReadError>, TimeoutError>,
    result: &Result<T, ProviderToolBodyRefusal>,
) -> bool {
    match result {
        Ok(body) => observed matches Ok(Ok(original)) && body == original,
        Err(ProviderToolBodyRefusal::TooLarge) => observed matches Ok(Err(_)),
        Err(ProviderToolBodyRefusal::TimedOut) => observed is Err,
    }
}

pub open spec fn provider_tool_decoded_credential_rule(
    text: Seq<u8>,
    credential: Seq<u8>,
    found: bool,
) -> bool {
    found == (credential.len() == 0 || exists |i: int| 0 <= i && i + credential.len() <= text.len()
        && #[trigger] text.subrange(i, i + credential.len() as int) == credential)
}

pub open spec fn provider_tool_response_json_rule(bytes: &[u8], result: Option<&[u8]>) -> bool {
    match result {
        None => bytes@.len() == 0,
        Some(body) => bytes@.len() > 0 && body@ == bytes@,
    }
}

pub open spec fn provider_header_reflects(header: (&[u8], &[u8]), credential: Seq<u8>) -> bool {
    provider_tool_credential_bytes_rule(header.0@, credential, true)
        || provider_tool_credential_bytes_rule(header.1@, credential, true)
}

pub open spec fn provider_response_headers_reflect_rule(headers: Seq<(&[u8], &[u8])>, credential: Seq<u8>, found: bool) -> bool {
    found <==> exists |i: int| 0 <= i < headers.len()
        && provider_header_reflects(#[trigger] headers[i], credential)
}

pub open spec fn provider_decoded_fields_reflect_rule(fields: Seq<&[u8]>, credential: Seq<u8>, found: bool) -> bool {
    found <==> exists |i: int| 0 <= i < fields.len()
        && provider_tool_decoded_credential_rule((#[trigger] fields[i])@, credential, true)
}

}
