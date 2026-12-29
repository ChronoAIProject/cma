use cma_runtime_wire::byte_sink::{
    append_u32, append_u64, bytes_field_u64, field_u32, field_u64, optional_field_u32,
    optional_field_u64, ByteSink,
};
use sha2::{Digest, Sha256};

#[derive(Default)]
struct RecordingSink(Vec<u8>);

impl ByteSink for RecordingSink {
    fn append(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }
}

#[test]
fn framing_keeps_both_widths_and_streams_in_order() {
    fn write(sink: &mut impl ByteSink) {
        sink.append(b":");
        append_u32(sink, 0x0123_4567);
        append_u64(sink, 0x0123_4567_89ab_cdef);
        field_u32(sink, "é");
        field_u64(sink, "中");
        bytes_field_u64(sink, &[0, 0xff]);
        optional_field_u32(sink, Some(""));
        optional_field_u32(sink, None);
        optional_field_u64(sink, Some("Q"));
        optional_field_u64(sink, None);
    }

    let literal = [
        b":".as_slice(),
        b"\x01\x23\x45\x67",
        b"\x01\x23\x45\x67\x89\xab\xcd\xef",
        b"\0\0\0\x02\xc3\xa9",
        b"\0\0\0\0\0\0\0\x03\xe4\xb8\xad",
        b"\0\0\0\0\0\0\0\x02\0\xff",
        b"\x01\0\0\0\0",
        b"\0",
        b"\x01\0\0\0\0\0\0\0\x01Q",
        b"\0",
    ]
    .concat();

    let mut recorded = RecordingSink::default();
    write(&mut recorded);
    assert_eq!(recorded.0, literal);

    let mut digest = Sha256::new();
    write(&mut digest);
    assert_eq!(
        format!("{:x}", digest.finalize()),
        "d3fd373f7e76cb3409736a408b6936626dc4d6ebfab8eff6ae36cc5e049959d1"
    );
}

#[test]
fn digest_hex_preserves_every_lowercase_nibble() {
    let input = [
        0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0xff, 0xee, 0xdd, 0xcc, 0xbb, 0xaa, 0x99,
        0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, 0x00, 0x10, 0x20, 0x30, 0x40, 0x50, 0x60,
        0x70, 0x80,
    ];
    assert_eq!(
        cma_runtime_wire::byte_sink::digest_hex(&input),
        "0123456789abcdefffeeddccbbaa998877665544332211001020304050607080"
    );
}

#[test]
fn digest_match_retains_exact_spelling() {
    use cma_runtime_wire::byte_sink::digest_matches;
    let canonical = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    assert!(digest_matches(canonical, canonical));
    assert!(!digest_matches(&canonical.to_uppercase(), canonical));
    assert!(!digest_matches(&canonical[1..], canonical));
    assert!(!digest_matches(&format!("{canonical} "), canonical));
}
