use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub open spec fn hex_digit(b: u8) -> bool {
    48 <= b <= 57 || 97 <= b <= 102
}

pub open spec fn digest_prefix(bytes: Seq<u8>) -> bool {
    bytes.take(7) =~= seq![115u8, 104u8, 97u8, 50u8, 53u8, 54u8, 58u8]
}

pub open spec fn digest_identifier(value: &str, valid: bool) -> bool {
    digest_bytes_rule(value.spec_bytes(), valid)
}

pub open spec fn digest_bytes_rule(bytes: Seq<u8>, valid: bool) -> bool {
    valid == {
    &&& bytes.len() == 71
    &&& digest_prefix(bytes)
    &&& forall |i: int| 7 <= i < 71 ==> hex_digit(#[trigger] bytes[i])
    }
}
}
