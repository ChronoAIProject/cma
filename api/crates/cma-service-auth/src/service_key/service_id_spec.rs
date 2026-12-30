verus! {

pub open spec fn service_id_separator(index: int) -> bool {
    index == 8 || index == 13 || index == 18 || index == 23
}

pub open spec fn service_id_byte(index: int, byte: u8) -> bool {
    if service_id_separator(index) {
        byte == b'-'
    } else {
        b'0' <= byte <= b'9' || b'a' <= byte <= b'f'
    }
}

pub open spec fn nonzero_service_id_digit(index: int, byte: u8) -> bool {
    !service_id_separator(index) && byte != b'0'
}

pub open spec fn service_id_spelling(bytes: Seq<u8>) -> bool {
    &&& bytes.len() == 36
    &&& forall |i: int| 0 <= i < 36 ==> service_id_byte(i, #[trigger] bytes[i])
    &&& exists |i: int| 0 <= i < 36 && nonzero_service_id_digit(i, #[trigger] bytes[i])
}

}
