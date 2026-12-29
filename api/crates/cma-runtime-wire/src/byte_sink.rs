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
    ::vstd::prelude::verus_trait_impl! {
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

// Rule — Render each digest byte as two lowercase hexadecimal characters, high nibble first.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures digest_hex_rule(bytes@, result@)))]
pub fn digest_hex(bytes: &[u8; 32]) -> String {
    let mut output = String::new();
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= 32, digest_hex_rule(bytes@.take(i as int), output@),
        decreases 32 - i,
    ))]
    while i < 32 {
        let byte = bytes[i];
        let high = byte / 16;
        let low = byte % 16;
        let high = if high < 10 {
            b'0' + high
        } else {
            b'a' + (high - 10)
        };
        let low = if low < 10 {
            b'0' + low
        } else {
            b'a' + (low - 10)
        };
        output.push(high as char);
        output.push(low as char);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(bytes@.take(i as int + 1).drop_last() =~= bytes@.take(i as int));
            assert(output@[2 * i as int] == hexadecimal_digit(byte as int / 16));
            assert(output@[2 * i as int + 1] == hexadecimal_digit(byte as int % 16));
        }
        i += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(bytes@.take(i as int) =~= bytes@);
    }
    output
}

// Rule — Accept only the exact stored spelling of the computed digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == digest_matches_rule(stored@, computed@),
))]
pub fn digest_matches(stored: &str, computed: &str) -> bool {
    stored == computed
}
