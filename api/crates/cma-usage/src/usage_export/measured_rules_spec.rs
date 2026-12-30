verus! {

pub open spec fn measured_page_prefix(prefix: Seq<u8>) -> bool {
    &&& prefix.len() > 0
    &&& prefix.last() == b'/'
    &&& forall |index: int| 0 <= index < prefix.len() ==> #[trigger] prefix[index] < 128
}

pub open spec fn measured_cursor_matches(prefix: Seq<u8>, cursor: Seq<u8>) -> bool {
    &&& cursor.len() >= prefix.len()
    &&& forall |index: int| 0 <= index < prefix.len() ==> #[trigger] cursor[index] == prefix[index]
}

pub open spec fn measured_page_rule(
    prefix: &str, after: Option<&str>, result: Option<MeasuredPageStart<'_>>,
) -> bool {
    let bytes = vstd::utf8::encode_utf8(prefix@);
    if !measured_page_prefix(bytes) {
        result.is_none()
    } else {
        match after {
            None => result matches Some(MeasuredPageStart::Prefix),
            Some(cursor) => if measured_cursor_matches(bytes, vstd::utf8::encode_utf8(cursor@)) {
                result matches Some(MeasuredPageStart::After(actual)) && actual@ == cursor@
            } else {
                result.is_none()
            },
        }
    }
}

pub open spec fn measured_key_shape_rule(fields: usize, result: bool) -> bool {
    result <==> fields == 1
}

pub open spec fn measured_identity_rule(
    key_matches: bool, ids: [bool; 3], labels: [bool; 4], result: bool,
) -> bool {
    result <==> key_matches
        && (forall |i: int| 0 <= i < 3 ==> #[trigger] ids@[i])
        && (forall |i: int| 0 <= i < 4 ==> #[trigger] labels@[i])
}

pub open spec fn measured_stream_rule(state: MeasuredStreamState, result: bool) -> bool {
    let ordered = state.tracking_start <= state.capture_start <= state.replay_minute <= state.next_minute;
    let aligned = state.capture_start % 60 == 0 && state.replay_minute % 60 == 0 && state.next_minute % 60 == 0;
    let head = match state.previous_digest_valid {
        None => state.sequence == 0,
        Some(valid) => state.sequence > 0 && valid,
    };
    result <==> ordered && aligned && head && state.sequence <= i64::MAX
        && (state.next_minute as int + 60) * 1000 <= i64::MAX
}

}
