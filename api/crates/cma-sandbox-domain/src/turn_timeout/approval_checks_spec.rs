use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn timeout_identifier_scalar(scalar: char) -> bool {
    32 <= scalar as u32 <= 126 || 160 <= scalar as u32
}

pub open spec fn timeout_identifier_rule(value: &str, max: usize, result: bool) -> bool {
    let spelling = value@;
    result == (0 < spelling.len() && value.spec_bytes().len() <= max
        && forall|i: int| 0 <= i < spelling.len() ==> timeout_identifier_scalar(#[trigger] spelling[i]))
}

pub open spec fn timeout_hex_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 70 || 97 <= byte <= 102
}

pub open spec fn timeout_hex_rule(value: &str, len: usize, result: bool) -> bool {
    let bytes = value.spec_bytes();
    result == (bytes.len() == len
        && forall|i: int| 0 <= i < bytes.len() ==> timeout_hex_byte(#[trigger] bytes[i]))
}

pub open spec fn approval_binding_rule(
    operation: &str, attempt: &str, provider: &str, digest: &str, result: bool,
) -> bool {
    result == (timeout_identifier_rule(operation, 256, true)
        && timeout_identifier_rule(attempt, 256, true)
        && timeout_identifier_rule(provider, 64, true)
        && timeout_hex_rule(digest, 64, true))
}

pub open spec fn approval_clock_rule(now: i64, valid_until: i64, result: bool) -> bool {
    result == (now <= valid_until)
}

}
