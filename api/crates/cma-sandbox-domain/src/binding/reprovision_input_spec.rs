use cma_types::clock::utc_text_result;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn preparation_id_byte(byte: u8) -> bool {
    let digit = b'0' <= byte <= b'9';
    let letter = b'a' <= byte <= b'z' || b'A' <= byte <= b'Z';
    digit || letter || matches!(byte, b'_' | b'-' | b':' | b'.')
}

pub open spec fn preparation_id_rule(value: &str, accepted: bool) -> bool {
    let bytes = value.spec_bytes();
    accepted <==> 0 < bytes.len() <= 512
        && forall |i: int| 0 <= i < bytes.len() ==> preparation_id_byte(#[trigger] bytes[i])
}

pub open spec fn preparation_stamp_rule(at: &str, result: Option<i64>) -> bool {
    match result {
        Some(seconds) => seconds >= 0 && utc_text_result(at, Some(seconds as u64)),
        None => utc_text_result(at, None),
    }
}

}
