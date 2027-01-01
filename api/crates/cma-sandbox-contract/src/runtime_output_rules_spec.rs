verus! {

pub open spec fn ack_identity_fits_rule(stream_bytes: usize, conversation_bytes: usize, payload_id_bytes: usize, result: bool) -> bool {
    result <==> (stream_bytes <= 36 && conversation_bytes <= 1024 && payload_id_bytes <= 64)
}

pub open spec fn ack_copy_bytes_rule(capacity: usize, source_bytes: usize, result: Option<usize>) -> bool {
    let copies = capacity as int + 1;
    let bytes = copies * source_bytes as int;
    if copies <= usize::MAX as int && bytes <= usize::MAX as int {
        result matches Some(actual) && actual as int == bytes
    } else {
        result is None
    }
}

}
