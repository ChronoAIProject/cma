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

}
