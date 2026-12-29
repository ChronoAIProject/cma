use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn home_identity_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 45 || byte == 95
}

pub open spec fn home_identity_rule(bytes: Seq<u8>) -> bool {
    bytes.len() == 43 && forall |i: int| 0 <= i < bytes.len() ==> home_identity_byte(#[trigger] bytes[i])
}

}
