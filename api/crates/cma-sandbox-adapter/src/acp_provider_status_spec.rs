verus! {

pub open spec fn status_prefix() -> Seq<u8> {
    seq![b'u', b'n', b'e', b'x', b'p', b'e', b'c', b't', b'e', b'd', b' ',
         b's', b't', b'a', b't', b'u', b's', b' ']
}

pub open spec fn status_scan_length(bytes: Seq<u8>) -> int {
    if bytes.len() < 128 { bytes.len() as int } else { 128 }
}

pub open spec fn status_whitespace(byte: u8) -> bool {
    byte == b' ' || byte == b'\t' || byte == b'\n' || byte == b'\x0C' || byte == b'\r'
}

pub open spec fn status_letter(byte: u8) -> bool {
    b'a' <= byte <= b'z' || b'A' <= byte <= b'Z'
}

pub open spec fn status_reason_byte(byte: u8) -> bool {
    status_letter(byte) || byte == b' ' || byte == b'-'
}

pub open spec fn status_start(bytes: Seq<u8>, start: int) -> bool {
    &&& 0 <= start < 9
    &&& start + status_prefix().len() + 4 <= status_scan_length(bytes)
    &&& forall |i: int| 0 <= i < start ==> status_whitespace(#[trigger] bytes[i])
    &&& !status_whitespace(bytes[start])
    &&& bytes.subrange(start, start + status_prefix().len()) =~= status_prefix()
}

pub open spec fn status_code_digits(bytes: Seq<u8>, digits: int) -> bool {
    &&& b'0' <= bytes[digits] <= b'9'
    &&& b'0' <= bytes[digits + 1] <= b'9'
    &&& b'0' <= bytes[digits + 2] <= b'9'
}

pub open spec fn status_reason_end(bytes: Seq<u8>, separator: int, end: int) -> bool {
    &&& separator + 1 < end < status_scan_length(bytes)
    &&& bytes[end] == b':'
    &&& forall |i: int| separator + 1 < i < end ==> status_reason_byte(#[trigger] bytes[i])
}

pub open spec fn status_separator(bytes: Seq<u8>, separator: int) -> bool {
    bytes[separator] == b':' || {
        &&& bytes[separator] == b' '
        &&& separator + 2 < status_scan_length(bytes)
        &&& status_letter(bytes[separator + 1])
        &&& exists |end: int| status_reason_end(bytes, separator, end)
    }
}

pub open spec fn status_decimal(bytes: Seq<u8>, digits: int) -> int {
    100 * (bytes[digits] - b'0') + 10 * (bytes[digits + 1] - b'0') + (bytes[digits + 2] - b'0')
}

pub open spec fn status_at(bytes: Seq<u8>, start: int) -> bool {
    let digits = start + status_prefix().len();
    status_start(bytes, start) && status_code_digits(bytes, digits) && status_separator(bytes, digits + 3)
}

pub open spec fn provider_status_rule(bytes: Seq<u8>, result: Option<u16>) -> bool {
    match result {
        Some(code) => exists |start: int| #[trigger] status_at(bytes, start)
            && code as int == status_decimal(bytes, start + status_prefix().len()),
        None => forall |start: int| !(#[trigger] status_at(bytes, start)),
    }
}

}
