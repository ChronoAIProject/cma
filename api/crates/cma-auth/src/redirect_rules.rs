//! Rules for the decoded sign-in target and task prefill text.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("redirect_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_LOGIN_URL_BYTES: usize = 4096;

// The browser task-prefill fixture in layer1-public/tests/fixtures supplies this route.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const TASK_PREFILL_PREFIX: &str = "/agent-manager?prefill=";

// Rule — Permit only printable ASCII in the return reference, excluding space, URL fragments and backslashes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures redirect_text_rule(value.spec_bytes(), result)))]
pub fn redirect_text_is_safe(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() <= MAX_LOGIN_URL_BYTES
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == safe_redirect_byte(*byte)))]
            |byte: &u8| -> bool { *byte > b' ' && *byte < 127 && !matches!(*byte, b'#' | b'\\') },
        )
}

// Rule — Agent share targets are available only in the interactive flow and have no query.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures share_return_rule(interactive, has_query, result)))]
pub fn share_return_allowed(interactive: bool, has_query: bool) -> bool {
    interactive && !has_query
}

// Rule — Exclude control and format scalars, backslash, and line and paragraph separators from prefill text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prefill_scalar_rule(character, result)))]
pub fn disallowed_task_prefill_char(character: char) -> bool {
    let scalar = character as u32;
    matches!(
        scalar,
        0x00..=0x1f | 0x7f..=0x9f | 0x5c | 0x2028 | 0x2029
    ) || matches!(
        scalar,
        0xad
                | 0x600..=0x605
                | 0x61c
                | 0x6dd
                | 0x70f
                | 0x890..=0x891
                | 0x8e2
                | 0x180e
                | 0x200b..=0x200f
                | 0x202a..=0x202e
                | 0x2060..=0x2064
                | 0x2066..=0x206f
                | 0xfeff
                | 0xfff9..=0xfffb
                | 0x110bd
                | 0x110cd
                | 0x13430..=0x1343f
                | 0x1bca0..=0x1bca3
                | 0x1d173..=0x1d17a
                | 0xe0001
                | 0xe0020..=0xe007f
    )
}

// Rule — Every component is opaque and the complete route is a supported sign-in destination.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures redirect_components_rule(segments, interactive, has_query, result)))]
pub fn redirect_components_allowed(segments: &[&str], interactive: bool, has_query: bool) -> bool {
    if !segments.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == opaque_redirect_component(segment)))]
        |segment: &&str| -> bool { crate::rules::opaque_path_segment(segment) },
    ) {
        return false;
    }
    match segments.len() {
        1 => {
            let page = segments[0];
            page == "agent-manager"
                || page == "event-gateway"
                || page == "image-manager"
                || page == "docs"
                || page == "usage"
                || page == "bots"
                || page == "profiles"
                || page == "marketplace"
        }
        2 => {
            let section = segments[0];
            section == "t"
                || section == "agents"
                || section == "sandboxes"
                || section == "bots"
                || (section == "docs" && segments[1] == "event-gateway")
                || (section == "triggers" && segments[1] == "manage")
        }
        3 => {
            let section = segments[0];
            let subsection = segments[1];
            section == "t"
                || (section == "triggers" && subsection == "manage")
                || (section == "agent-manager"
                    && subsection == "share"
                    && share_return_allowed(interactive, has_query))
                || ((section == "profiles" || section == "marketplace")
                    && (subsection == "agent"
                        || subsection == "workspace"
                        || subsection == "sandbox"))
        }
        4 => segments[0] == "triggers" && segments[1] == "manage" && segments[3] == "embed",
        5 => {
            segments[0] == "auth"
                && segments[1] == "bot-father"
                && segments[2] == "link"
                && segments[4] == "complete"
        }
        _ => false,
    }
}

// Rule — Read an ASCII hexadecimal digit as its base-sixteen value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == ascii_hex_value(byte)))]
fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

// Rule — Read one complete percent escape, plus-space or literal form byte.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures offset >= input.len() ==> result is None,
    offset < input.len() ==> result == prefill_unit(input@.skip(offset as int)),
    result is Some ==> 1 <= result->Some_0.1 <= input.len() - offset))]
fn decode_prefill_unit(input: &[u8], offset: usize) -> Option<(u8, usize)> {
    if offset >= input.len() {
        return None;
    }
    match input[offset] {
        b'+' => Some((b' ', 1)),
        b'%' if input.len() - offset >= 3 => {
            let high = hex_digit(input[offset + 1])?;
            let low = hex_digit(input[offset + 2])?;
            Some((high * 16 + low, 3))
        }
        byte if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'*' | b'-') => {
            Some((byte, 1))
        }
        _ => None,
    }
}

// Rule — Decode every complete form unit in its original order and refuse any unrecognized byte or escape.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures match result {
    Some(output) => decoded_prefill(input@) == Some(output@),
    None => decoded_prefill(input@) is None,
}))]
pub fn decode_prefill_bytes(input: &[u8]) -> Option<Vec<u8>> {
    let mut output = Vec::with_capacity(input.len());
    let mut offset = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(input@.skip(0) =~= input@);
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            offset <= input.len(),
            decoded_prefill(input@) == decoded_tail(output@, input@.skip(offset as int)),
        decreases input.len() - offset
    ))]
    while offset < input.len() {
        let unit = decode_prefill_unit(input, offset);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(input@.skip(offset as int).len() > 0);
            reveal_with_fuel(decoded_prefill, 2);
        }
        let (byte, consumed) = unit?;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let remaining = input@.skip(offset as int);
            let tail = input@.skip(offset as int + consumed as int);
            assert(remaining.skip(consumed as int) =~= tail);
            assert(decoded_tail(output@, remaining)
                == decoded_tail(output@ + seq![byte], tail)) by {
                reveal_with_fuel(decoded_prefill, 2);
                if let Some(decoded) = decoded_prefill(tail) {
                    assert(output@ + (seq![byte] + decoded)
                        =~= (output@ + seq![byte]) + decoded);
                }
            }
        }
        output.push(byte);
        offset += consumed;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(input@.skip(offset as int).len() == 0);
        reveal_with_fuel(decoded_prefill, 2);
        assert(output@ + seq![] =~= output@);
    }
    Some(output)
}

// Rule — The sign-in path has a 256-byte limit and forbids percent escapes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures redirect_path_rule(path.spec_bytes(), result)))]
pub fn redirect_path_is_safe(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() <= 256
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == (*byte != 37)))]
            |byte: &u8| -> bool { *byte != b'%' },
        )
}

// Rule — Only the Bot setup or Sandbox tab query name is available on its corresponding route.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures redirect_query_key_rule(path, key, result)))]
pub fn redirect_query_key_allowed(path: &str, key: &str) -> bool {
    let sandbox_prefix = [
        b'/', b's', b'a', b'n', b'd', b'b', b'o', b'x', b'e', b's', b'/',
    ];
    (path == "/bots/new" && key == "setup")
        || (path.as_bytes().starts_with(&sandbox_prefix) && key == "tab")
}

// Rule — Apply the same 2048-byte budget to submitted and canonical encoded prefill.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prefill_encoded_length_rule(bytes, result)))]
pub fn prefill_encoded_length_allowed(bytes: usize) -> bool {
    bytes <= 2048
}

// Rule — Limit the decoded prefill text to 512 Unicode scalar values.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prefill_text_length_rule(scalars, result)))]
pub fn prefill_text_length_allowed(scalars: usize) -> bool {
    scalars <= 512
}

// Rule — A parsed query is empty or has one key allowed for the exact destination.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures redirect_query_rule(path, first, more, allowed),
))]
pub fn redirect_query_allowed(path: &str, first: Option<&str>, more: bool) -> bool {
    !more && match first {
        Some(key) => redirect_query_key_allowed(path, key),
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedirectPath {
    Root,
    Components,
    Refuse,
}

// Rule — Keep the exact root and inspect components only on safe absolute paths.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures redirect_path_plan_rule(path, plan),
))]
pub fn redirect_path_plan(path: &str) -> RedirectPath {
    if path == "/" {
        RedirectPath::Root
    } else if redirect_path_is_safe(path) && path.as_bytes().starts_with(&[b'/']) {
        RedirectPath::Components
    } else {
        RedirectPath::Refuse
    }
}

// Rule — Require nonblank prefill text within the scalar budget and free of blocked scalars.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures decoded_prefill_text_rule(text, allowed),
))]
pub fn decoded_prefill_text_allowed(text: &str) -> bool {
    cma_types::nonblank(text)
        && prefill_text_length_allowed(text.chars().count())
        && text.chars().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures prefill_scalar_rule(scalar, !allowed)))]
            |scalar: char| -> bool { !disallowed_task_prefill_char(scalar) },
        )
}

// Rule — Select the original encoded bytes only after the exact task-prefill prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(remaining =>
    ensures task_prefill_prefix_rule(raw, remaining),
))]
pub fn task_prefill_encoded_tail(raw: &[u8]) -> Option<&[u8]> {
    let prefix = TASK_PREFILL_PREFIX.as_bytes();
    if raw.starts_with(prefix) {
        Some(raw.split_at(prefix.len()).1)
    } else {
        None
    }
}
