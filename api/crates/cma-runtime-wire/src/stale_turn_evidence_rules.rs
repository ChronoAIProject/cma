//! Exact stale-turn producer evidence checks.
use crate::{stale_turn::SealedOutput, RuntimeOutputSource};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stale_turn_evidence_rules_spec.rs");

/// The parser observation can authenticate only the retained 36-byte spelling.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures stale_stream_observation(width, parsed, valid)))]
pub fn stream_evidence_matches(width: usize, parsed: bool) -> bool {
    width == 36 && parsed
}

// Rule — Pass only the exact 36-byte stream spelling to the UUID parser and return its result.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires stream_parser_ready(stream, parse),
    ensures observed_stream_valid(stream, parse, result),
))]
pub fn valid_stream_with<'a>(stream: &'a String, parse: impl Fn(&'a String) -> bool) -> bool {
    let width = stream.as_str().as_bytes().len();
    stream_evidence_matches(width, true) && parse(stream)
}

/// Both ASCII hexadecimal cases are part of the retained producer format.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures stale_hex_width(bytes@, width, valid)))]
pub fn ascii_hex_has_width(bytes: &[u8], width: usize) -> bool {
    if bytes.len() != width {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes.len() == width,
            forall |i: int| 0 <= i < index ==> stale_hex_byte(#[trigger] bytes@[i]),
    ))]
    for index in 0..bytes.len() {
        let byte = bytes[index];
        if !(byte.is_ascii_digit()
            || (b'a'..=b'f').contains(&byte)
            || (b'A'..=b'F').contains(&byte))
        {
            return false;
        }
    }
    true
}

/// Empty evidence matches no output, and an output source must agree in every field.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures stale_durable_output(output, durable, valid)))]
pub fn durable_output_agrees(output: &SealedOutput, durable: Option<&RuntimeOutputSource>) -> bool {
    match (output, durable) {
        (SealedOutput::Empty { .. }, None) => true,
        (SealedOutput::Through { source }, Some(durable)) => {
            source.stream_id.as_str() == durable.stream_id.as_str()
                && source.cursor == durable.cursor
                && source.native_conversation_id.as_str() == durable.native_conversation_id.as_str()
                && source.payload_sha256.as_str() == durable.payload_sha256.as_str()
        }
        _ => false,
    }
}
