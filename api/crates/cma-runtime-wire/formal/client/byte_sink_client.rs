use cma_runtime_wire::byte_sink::{
    append_u32, append_u64, bytes_field_u64, field_u32, field_u64, optional_field_u32,
    optional_field_u64, ByteSink,
};

verus! {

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
    assert(sink.written() =~= before + seq![1u8, 35u8, 69u8, 103u8, 137u8, 171u8, 205u8, 239u8]); // checks append_u64_rule with check_append_u64 in byte_sink::framing_keeps_both_widths_and_streams_in_order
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

}
