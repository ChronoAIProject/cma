verus! {

pub open spec fn uuid_position(index: int, byte: u8) -> bool {
    let separator = index == 8 || index == 13 || index == 18 || index == 23;
    let hex = 48 <= byte <= 57 || 97 <= byte <= 102;
    &&& (separator ==> byte == 45)
    &&& (!separator ==> hex)
    &&& (index == 14 ==> byte == 52)
    &&& (index == 19 ==> byte == 56 || byte == 57 || byte == 97 || byte == 98)
}

pub open spec fn canonical_v4_uuid_rule(bytes: Seq<u8>, result: bool) -> bool {
    result <==> bytes.len() == 36 && forall|i: int| 0 <= i < 36 ==> uuid_position(i, #[trigger] bytes[i])
}

}
