use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn canonical_uuid_hex(byte: u8) -> bool {
    b'0' <= byte <= b'9' || b'a' <= byte <= b'f'
}

pub open spec fn uuid_separator(index: int) -> bool {
    index == 8 || index == 13 || index == 18 || index == 23
}

pub open spec fn uuid_byte(index: int, byte: u8) -> bool {
    if uuid_separator(index) { byte == b'-' } else { canonical_uuid_hex(byte) }
}

pub open spec fn nonzero_uuid_digit(index: int, byte: u8) -> bool {
    !uuid_separator(index) && byte != b'0'
}

pub open spec fn canonical_uuid_rule(bytes: Seq<u8>) -> bool {
    &&& bytes.len() == 36
    &&& forall |i: int| 0 <= i < 36 ==> uuid_byte(i, #[trigger] bytes[i])
    &&& exists |i: int| 0 <= i < 36 && nonzero_uuid_digit(i, #[trigger] bytes[i])
}
}
