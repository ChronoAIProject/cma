use cma_runtime_wire::byte_sink::{
    append_u32, append_u64, bytes_field_u64, digest_hex, digest_matches, field_u32, field_u64,
    optional_field_u32, optional_field_u64, ByteSink,
};

verus! {

pub struct VerifiedRecordingSink {
    pub bytes: Vec<u8>,
}

impl ByteSink for VerifiedRecordingSink {
    open spec fn written(&self) -> Seq<u8> {
        self.bytes@
    }

    fn append(&mut self, bytes: &[u8]) {
        let mut i = 0;
        while i < bytes.len()
            invariant
                i <= bytes@.len(),
                self.bytes@ =~= old(self).bytes@ + bytes@.take(i as int),
            decreases bytes@.len() - i,
        {
            self.bytes.push(bytes[i]);
            i += 1;
        }
    }
}

pub fn framing_contract_has_a_recording_implementation() {
    let mut sink = VerifiedRecordingSink { bytes: Vec::new() };
    append_u32(&mut sink, 0x0123_4567);
    assert(sink.bytes@ =~= seq![1u8, 35u8, 69u8, 103u8]);
}

spec fn appended_field(before: Seq<u8>, after: Seq<u8>, width: nat, text: Seq<u8>) -> bool {
    let start = before.len() as int;
    let payload_start = start + width;
    &&& after.len() == payload_start + text.len()
    &&& after.take(start) =~= before
    &&& after.skip(payload_start) =~= text
}

spec fn appended_optional(before: Seq<u8>, after: Seq<u8>, width: nat, text: Option<Seq<u8>>) -> bool {
    match text {
        Some(text) => appended_field(before.push(1u8), after, width, text),
        None => after =~= before.push(0u8),
    }
}

pub fn check_append_u64(sink: &mut impl ByteSink) {
    let ghost before = sink.written();
    append_u64(sink, 0x0123_4567_89ab_cdef);
    let ghost literal = seq![1u8, 35u8, 69u8, 103u8, 137u8, 171u8, 205u8, 239u8];
    assert(sink.written() == before + literal) by { // checks append_u64_rule with check_append_u64 in byte_sink::framing_keeps_both_widths_and_streams_in_order
        assert(cma_runtime_wire::byte_sink::be_u64(0x0123_4567_89ab_cdef) =~= literal) by (compute);
    };
}

pub fn check_append_u32(sink: &mut impl ByteSink) {
    let ghost before = sink.written();
    append_u32(sink, 0x0123_4567);
    assert(sink.written() =~= before + seq![1u8, 35u8, 69u8, 103u8]); // checks append_u32_rule with check_append_u32 in byte_sink::framing_keeps_both_widths_and_streams_in_order
}

pub fn check_bytes_field_u64(sink: &mut impl ByteSink, text: &[u8]) {
    let ghost before = sink.written();
    bytes_field_u64(sink, text);
    assert(appended_field(before, sink.written(), 8, text@)); // checks bytes_field_u64_rule with check_bytes_field_u64 in byte_sink::framing_keeps_both_widths_and_streams_in_order
}

pub fn check_field_u64(sink: &mut impl ByteSink, text: &str) {
    let ghost before = sink.written();
    field_u64(sink, text);
    assert(appended_field(before, sink.written(), 8, text.spec_bytes())); // checks field_u64_rule with check_field_u64 in byte_sink::framing_keeps_both_widths_and_streams_in_order
}

pub fn check_field_u32(sink: &mut impl ByteSink, text: &str) {
    let ghost before = sink.written();
    field_u32(sink, text);
    assert(appended_field(before, sink.written(), 4, text.spec_bytes())); // checks field_u32_rule with check_field_u32 in byte_sink::framing_keeps_both_widths_and_streams_in_order
}

spec fn text_bytes(text: Option<&str>) -> Option<Seq<u8>> {
    match text {
        Some(value) => Some(value.spec_bytes()),
        None => None,
    }
}

pub fn check_optional_field_u64(sink: &mut impl ByteSink, text: Option<&str>) {
    let ghost before = sink.written();
    optional_field_u64(sink, text);
    assert(appended_optional(before, sink.written(), 8, text_bytes(text))); // checks optional_field_u64_rule with check_optional_field_u64 in byte_sink::framing_keeps_both_widths_and_streams_in_order
}

pub fn check_optional_field_u32(sink: &mut impl ByteSink, text: Option<&str>) {
    let ghost before = sink.written();
    optional_field_u32(sink, text);
    assert(appended_optional(before, sink.written(), 4, text_bytes(text))); // checks optional_field_u32_rule with check_optional_field_u32 in byte_sink::framing_keeps_both_widths_and_streams_in_order
}

pub fn check_digest_hex(input: &[u8; 32]) {
    let result = digest_hex(input);
    let ghost digits = result@;
    let ghost alphabet = seq!['0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'a', 'b', 'c', 'd', 'e', 'f'];
    let ghost expected = digits.len() == 64 && forall |i: int| 0 <= i < 32 ==> {
        let byte = #[trigger] input@[i] as int;
        digits[i * 2] == alphabet[byte / 16]
            && digits[i * 2 + 1] == alphabet[byte % 16]
    };
    assert(expected); // checks digest_hex_rule with check_digest_hex in byte_sink::digest_hex_preserves_every_lowercase_nibble
}

pub fn check_digest_matches(stored: &str, computed: &str) {
    let matches = digest_matches(stored, computed);
    let ghost different = stored@.len() != computed@.len()
        || exists |i: int| 0 <= i < stored@.len() && #[trigger] stored@[i] != computed@[i];
    assert(!matches == different) by { // checks digest_matches_rule with check_digest_matches in byte_sink::digest_match_retains_exact_spelling
        if !different {
            assert(stored@ =~= computed@);
        }
    };
}

}
