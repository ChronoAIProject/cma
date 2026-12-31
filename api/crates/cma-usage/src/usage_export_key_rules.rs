#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("usage_export_key_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MeasuredPageStart<'a> {
    Prefix,
    After(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures measured_page_rule(prefix, after, result)))]
pub fn measured_page_start<'a>(
    prefix: &str,
    after: Option<&'a str>,
) -> Option<MeasuredPageStart<'a>> {
    let bytes = prefix.as_bytes();
    if bytes.is_empty() || bytes[bytes.len() - 1] != b'/' {
        return None;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes@ == vstd::utf8::encode_utf8(prefix@), index <= bytes.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] bytes@[i] < 128,
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        if bytes[index] >= 128 {
            return None;
        }
        index += 1;
    }
    let Some(cursor_text) = after else {
        return Some(MeasuredPageStart::Prefix);
    };
    let cursor = cursor_text.as_bytes();
    if cursor.len() < bytes.len() {
        return None;
    }
    index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant after == Some(cursor_text),
            bytes@ == vstd::utf8::encode_utf8(prefix@), cursor@ == vstd::utf8::encode_utf8(cursor_text@),
            index <= bytes.len() <= cursor.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] cursor@[i] == bytes@[i],
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        if cursor[index] != bytes[index] {
            return None;
        }
        index += 1;
    }
    Some(MeasuredPageStart::After(cursor_text))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures measured_key_shape_rule(fields, result)))]
pub fn measured_key_shape(fields: usize) -> bool {
    fields == 1
}
