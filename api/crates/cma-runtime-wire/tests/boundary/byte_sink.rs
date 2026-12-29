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
