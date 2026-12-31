verus! {

pub open spec fn stale_stream_observation(width: usize, parsed: bool, valid: bool) -> bool {
    valid == (parsed && width == 36)
}

#[verifier::prophetic]
pub open spec fn stream_parser_ready<'a, P: Fn(&'a String) -> bool>(
    stream: &'a String, parse: P,
) -> bool {
    vstd::utf8::encode_utf8(stream@).len() == 36 ==> parse.requires((stream,))
}

#[verifier::prophetic]
pub open spec fn observed_stream_valid<'a, P: Fn(&'a String) -> bool>(
    stream: &'a String, parse: P, result: bool,
) -> bool {
    if vstd::utf8::encode_utf8(stream@).len() == 36 {
        parse.ensures((stream,), result)
    } else {
        !result
    }
}

pub open spec fn stale_hex_byte(byte: u8) -> bool {
    b'0' <= byte <= b'9' || b'a' <= byte <= b'f' || b'A' <= byte <= b'F'
}

pub open spec fn stale_hex_width(value: Seq<u8>, width: usize, valid: bool) -> bool {
    valid == (value.len() == width
        && (forall |i: int| 0 <= i < value.len() ==> stale_hex_byte(#[trigger] value[i])))
}

pub open spec fn stale_durable_output(
    output: &SealedOutput,
    durable: Option<&RuntimeOutputSource>,
    valid: bool,
) -> bool {
    valid == match (output, durable) {
        (SealedOutput::Empty { .. }, None) => true,
        (SealedOutput::Through { source }, Some(observation)) => {
            (source.stream_id@, source.cursor, source.native_conversation_id@, source.payload_sha256@)
                == (observation.stream_id@, observation.cursor, observation.native_conversation_id@, observation.payload_sha256@)
        }
        _ => false,
    }
}

}
