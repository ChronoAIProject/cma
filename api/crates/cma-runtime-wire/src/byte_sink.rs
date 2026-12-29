//! Streaming byte framing for the runtime's retained request identities.

use sha2::{Digest, Sha256};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("byte_sink_spec.rs");

/// A destination for ordered fragments of one request's byte stream.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub trait ByteSink {
    #[cfg(verus_keep_ghost)]
    verus_trait_impl! {
        // A verified implementation supplies its own view of the bytes written.
        closed spec fn written(&self) -> Seq<u8> {
            Seq::empty()
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(
        ensures final(self).written() =~= old(self).written() + bytes@,
    ))]
    fn append(&mut self, bytes: &[u8]);
}

impl ByteSink for Sha256 {
    // formal: blocked — Pass these bytes to the streaming SHA-256 state. | sha2 | The hash implementation belongs to the sha2 library. | byte_sink::framing_keeps_both_widths_and_streams_in_order
    fn append(&mut self, bytes: &[u8]) {
        self.update(bytes);
    }
}

// Rule — Append an unsigned integer as eight most-significant-byte-first bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures append_u64_rule(old(sink).written(), final(sink).written(), value),
))]
pub fn append_u64(sink: &mut impl ByteSink, value: u64) {
    let bytes = [
        (value / 72_057_594_037_927_936) as u8,
        ((value / 281_474_976_710_656) % 256) as u8,
        ((value / 1_099_511_627_776) % 256) as u8,
        ((value / 4_294_967_296) % 256) as u8,
        ((value / 16_777_216) % 256) as u8,
        ((value / 65_536) % 256) as u8,
        ((value / 256) % 256) as u8,
        (value % 256) as u8,
    ];
    sink.append(&bytes);
}

// Rule — Append an unsigned integer as four most-significant-byte-first bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures append_u32_rule(old(sink).written(), final(sink).written(), value),
))]
pub fn append_u32(sink: &mut impl ByteSink, value: u32) {
    let bytes = [
        (value / 16_777_216) as u8,
        ((value / 65_536) % 256) as u8,
        ((value / 256) % 256) as u8,
        (value % 256) as u8,
    ];
    sink.append(&bytes);
}

// Rule — Append the eight-byte count followed by every original byte.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures bytes_field_u64_rule(old(sink).written(), final(sink).written(), value@),
))]
pub fn bytes_field_u64(sink: &mut impl ByteSink, value: &[u8]) {
    append_u64(sink, value.len() as u64);
    sink.append(value);
}

// Rule — Append the eight-byte count of UTF-8 bytes followed by the original text.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures field_u64_rule(old(sink).written(), final(sink).written(), value.spec_bytes()),
))]
pub fn field_u64(sink: &mut impl ByteSink, value: &str) {
    bytes_field_u64(sink, value.as_bytes());
}

// Rule — Append the saturated four-byte count of UTF-8 bytes followed by the original text.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures field_u32_rule(old(sink).written(), final(sink).written(), value.spec_bytes()),
))]
pub fn field_u32(sink: &mut impl ByteSink, value: &str) {
    let bytes = value.as_bytes();
    let len = if bytes.len() > u32::MAX as usize {
        u32::MAX
    } else {
        bytes.len() as u32
    };
    append_u32(sink, len);
    sink.append(bytes);
}

// Rule — Append a presence byte and, when present, the eight-byte framed text.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures optional_field_u64_rule(old(sink).written(), final(sink).written(), optional_bytes(value)),
))]
pub fn optional_field_u64(sink: &mut impl ByteSink, value: Option<&str>) {
    if let Some(value) = value {
        sink.append(&[1]);
        field_u64(sink, value);
    } else {
        sink.append(&[0]);
    }
}

// Rule — Append a presence byte and, when present, the four-byte framed text.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures optional_field_u32_rule(old(sink).written(), final(sink).written(), optional_bytes(value)),
))]
pub fn optional_field_u32(sink: &mut impl ByteSink, value: Option<&str>) {
    if let Some(value) = value {
        sink.append(&[1]);
        field_u32(sink, value);
    } else {
        sink.append(&[0]);
    }
}

// Rule — Render the digest's 32 bytes as 64 lowercase hexadecimal characters in byte order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hex_digest_rule(bytes@, result@)))]
pub fn hex_digest(bytes: &[u8; 32]) -> String {
    let mut encoded = String::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= 32,
        encoded@ =~= hex_render_prefix(bytes@, index as nat),
        decreases 32 - index
    ))]
    while index < 32 {
        let byte = bytes[index];
        encoded.push(hex_digit(byte / 16));
        encoded.push(hex_digit(byte % 16));
        index += 1;
    }
    encoded
}

// Rule — Map a nibble to its lowercase hexadecimal character.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires value < 16, ensures result == lower_hex_digit(value as int)))]
pub fn hex_digit(value: u8) -> char {
    if value < 10 {
        (b'0' + value) as char
    } else {
        (b'a' + value - 10) as char
    }
}
