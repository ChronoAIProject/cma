//! Request admission for the provider-tool relay.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_tool_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const BEARER_PREFIX: [u8; 7] = [b'B', b'e', b'a', b'r', b'e', b'r', b' '];

#[cfg_attr(verus_keep_ghost, verus_verify)]
const IDENTITY_ENCODING: [u8; 8] = [b'i', b'd', b'e', b'n', b't', b'i', b't', b'y'];

#[cfg_attr(verus_keep_ghost, verus_verify)]
const JSON_MEDIA: [u8; 16] = [
    b'a', b'p', b'p', b'l', b'i', b'c', b'a', b't', b'i', b'o', b'n', b'/', b'j', b's', b'o', b'n',
];

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RESPONSE_BYTES: usize = 4 * 1024 * 1024;

// Rule — Require a relative request target without a query or declared content encoding.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    provider_tool_target_rule(query, scheme, authority, content_encoding, allowed)
))]
pub fn provider_tool_target(
    query: bool,
    scheme: bool,
    authority: bool,
    content_encoding: bool,
) -> bool {
    !(query || scheme || authority || content_encoding)
}

// Rule — Recognize only the supported version, setup methods, and tool invocation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_tool_setup_rule(version, method, result)))]
pub fn provider_tool_setup(version: &str, method: &str) -> Option<bool> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("2.0");
        reveal_strlit("initialize");
        reveal_strlit("ping");
        reveal_strlit("tools/list");
        reveal_strlit("notifications/initialized");
        reveal_strlit("tools/call");
    }
    // JSON-RPC 2.0 §4 defines the version field. The relay supports the existing MCP method subset.
    if version != "2.0" {
        None
    } else if method == "tools/call" {
        Some(false)
    } else if method == "initialize"
        || method == "ping"
        || method == "tools/list"
        || method == "notifications/initialized"
    {
        Some(true)
    } else {
        None
    }
}

// Rule — Borrow the exact 136-byte capability after the Bearer prefix only when it has no Unicode whitespace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_tool_capability_rule(value, result)))]
pub fn provider_tool_capability(value: &str) -> Option<&str> {
    let prefix = BEARER_PREFIX;
    let bytes = value.as_bytes();
    if bytes.len() != prefix.len() + 136 || !bytes.starts_with(&prefix) {
        return None;
    }
    let prefix_len = prefix.len();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        use vstd::utf8::*;
        encode_utf8_valid_utf8(value@);
        assert(is_char_boundary(bytes@, prefix_len as int)) by {
            reveal_with_fuel(valid_utf8, 8);
            reveal_with_fuel(is_char_boundary, 8);
        };
    }
    let capability = value.split_at(prefix_len).1;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        use vstd::utf8::*;
        assert(capability.spec_bytes() =~= bytes@.skip(7));
        assert(capability.spec_bytes() == encode_utf8(capability@));
        encode_utf8_decode_utf8(capability@);
    }
    if capability.chars().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(clean: bool => ensures clean == !scalar.is_whitespace()))]
        |scalar: char| !scalar.is_whitespace(),
    ) {
        Some(capability)
    } else {
        None
    }
}

// Rule — Accept non-redirection responses whose first encoding header is absent or exactly identity.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures provider_tool_response_head_rule(status, encoding, allowed)))]
pub fn provider_tool_response_head(status: u16, encoding: Option<&[u8]>) -> bool {
    // http 1.5.0 StatusCode::is_redirection uses the RFC 9110 section 15.4 range.
    if (300..400).contains(&status) {
        return false;
    }
    match encoding {
        None => true,
        Some(bytes) => {
            let identity = IDENTITY_ENCODING;
            let accepted = bytes.len() == identity.len() && bytes.starts_with(&identity);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                if accepted {
                    assert(bytes@ =~= identity@);
                }
            }
            accepted
        }
    }
}

// Rule — Append each response chunk only within the remaining inclusive four-MiB budget.
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures provider_tool_response_chunk_rule(received, chunk, fits)))]
pub fn provider_tool_response_chunk(received: usize, chunk: usize) -> bool {
    chunk <= RESPONSE_BYTES.saturating_sub(received)
}

// Rule — Refuse any exact occurrence of the nonempty credential in the response bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures provider_tool_credential_bytes_rule(bytes@, credential@, found)))]
pub fn provider_tool_credential_bytes(bytes: &[u8], credential: &[u8]) -> bool {
    if credential.is_empty() || credential.len() > bytes.len() {
        return false;
    }
    // The byte slice search can skip the window scan when its last byte is absent.
    let tail = credential[credential.len() - 1];
    if !bytes.contains(&tail) {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall |i: int| 0 <= i && i + credential@.len() <= bytes@.len()
                implies #[trigger] bytes@.subrange(i, i + credential@.len() as int) != credential@ by {
                if bytes@.subrange(i, i + credential@.len() as int) == credential@ {
                    let end = i + credential@.len() - 1;
                    assert(bytes@[end] == tail);
                    assert(bytes@.contains(tail));
                }
            }
        }
        return false;
    }
    let last = bytes.len() - credential.len();
    let mut offset = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 < credential@.len() <= bytes@.len(),
            last + credential@.len() == bytes@.len(),
            last < usize::MAX,
            offset <= last + 1,
            forall |i: int| 0 <= i < offset ==> #[trigger]
                bytes@.subrange(i, i + credential@.len() as int) != credential@,
        decreases last + 1 - offset,
    ))]
    while offset <= last {
        let rest = bytes.split_at(offset).1;
        if rest.starts_with(credential) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(bytes@.subrange(offset as int, offset as int + credential@.len() as int) =~= credential@);
            }
            return true;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(bytes@.subrange(offset as int, offset as int + credential@.len() as int) != credential@);
        }
        offset += 1;
    }
    false
}

// Rule — Match the trimmed media type token to application/json using only ASCII case folding.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures provider_tool_json_media_rule(token@, allowed)))]
pub fn provider_tool_json_media(token: &[u8]) -> bool {
    // RFC 9110 section 8.3.1 makes media type and subtype names case-insensitive.
    let expected = JSON_MEDIA;
    if token.len() != expected.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= token@.len(),
            token@.len() == expected@.len(),
            expected@ == provider_tool_json_bytes(),
            forall |i: int| 0 <= i < index ==> provider_tool_media_byte(#[trigger] token@[i], expected@[i]),
        decreases token@.len() - index,
    ))]
    while index < expected.len() {
        let byte = token[index];
        let target = expected[index];
        if byte != target && (!matches!(byte, b'A'..=b'Z') || byte + (b'a' - b'A') != target) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!provider_tool_media_byte(token@[index as int], expected@[index as int]));
            }
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Preserve the first optional header only when a second value is absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_tool_single_header_rule(&first, &second, &result)))]
pub fn provider_tool_single_header<T, U>(
    first: Option<T>,
    second: Option<U>,
) -> Result<Option<T>, ()> {
    if second.is_some() {
        Err(())
    } else {
        Ok(first)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProviderToolBodyRefusal {
    TimedOut,
    TooLarge,
}

// Rule — Preserve the exact bounded body, distinguishing an expired timer from a failed read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_tool_body_rule(&observed, &result)))]
pub fn provider_tool_body<T, ReadError, TimeoutError>(
    observed: Result<Result<T, ReadError>, TimeoutError>,
) -> Result<T, ProviderToolBodyRefusal> {
    match observed {
        Ok(Ok(body)) => Ok(body),
        Ok(Err(_)) => Err(ProviderToolBodyRefusal::TooLarge),
        Err(_) => Err(ProviderToolBodyRefusal::TimedOut),
    }
}

// Rule — A decoded JSON string or key reflects the credential whenever it contains the exact text, including empty text.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures provider_tool_decoded_credential_rule(text@, credential@, found)))]
pub fn provider_tool_decoded_credential(text: &[u8], credential: &[u8]) -> bool {
    credential.is_empty() || provider_tool_credential_bytes(text, credential)
}

// Rule — Decode every nonempty upstream body as JSON and preserve the exact received bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_tool_response_json_rule(bytes, result)))]
pub fn provider_tool_response_json(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.is_empty() {
        None
    } else {
        Some(bytes)
    }
}

// Rule — Refuse a response if the nonempty credential occurs in any original header name or value.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures provider_response_headers_reflect_rule(headers@, credential@, found)))]
pub fn provider_response_headers_reflect(headers: &[(&[u8], &[u8])], credential: &[u8]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= headers.len(),
            forall |i: int| 0 <= i < index ==>
                !provider_header_reflects(#[trigger] headers@[i], credential@),
        decreases headers.len() - index,
    ))]
    while index < headers.len() {
        let (name, value) = headers[index];
        if provider_tool_credential_bytes(name, credential)
            || provider_tool_credential_bytes(value, credential)
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(provider_header_reflects(headers@[index as int], credential@));
            }
            return true;
        }
        index += 1;
    }
    false
}

// Rule — Refuse if any decoded string or object key contains the original credential text.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures provider_decoded_fields_reflect_rule(fields@, credential@, found)))]
pub fn provider_decoded_fields_reflect(fields: &[&[u8]], credential: &[u8]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= fields.len(),
            forall |i: int| 0 <= i < index ==>
                !provider_tool_decoded_credential_rule((#[trigger] fields@[i])@, credential@, true),
        decreases fields.len() - index,
    ))]
    while index < fields.len() {
        if provider_tool_decoded_credential(fields[index], credential) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(provider_tool_decoded_credential_rule(fields@[index as int]@, credential@, true));
            }
            return true;
        }
        index += 1;
    }
    false
}
