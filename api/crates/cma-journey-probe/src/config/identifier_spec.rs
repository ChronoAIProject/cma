use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn journey_identifier_byte(byte: u8) -> bool {
    ||| 48 <= byte <= 57
    ||| 65 <= byte <= 90
    ||| 97 <= byte <= 122
    ||| byte == 45 || byte == 46 || byte == 58 || byte == 95
}

pub open spec fn journey_identifier_rule(value: &str, valid: bool) -> bool {
    let bytes = value.spec_bytes();
    valid == (1 <= bytes.len() <= 128
        && !(bytes =~= seq![46u8] || bytes =~= seq![46u8, 46u8])
        && forall |i: int| 0 <= i < bytes.len() ==> journey_identifier_byte(#[trigger] bytes[i]))
}

}
