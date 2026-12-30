verus! {

pub open spec fn address_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122
        || byte == 45 || byte == 46 || byte == 95
}

pub open spec fn address_part_rule(bytes: Seq<u8>, result: bool) -> bool {
    result <==> (1 <= bytes.len() <= 64
        && forall |index: int| 0 <= index < bytes.len() ==> address_byte(#[trigger] bytes[index]))
}

} // verus!
