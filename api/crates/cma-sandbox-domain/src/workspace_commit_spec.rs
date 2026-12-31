use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn workspace_hex_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 70 || 97 <= byte <= 102
}

pub open spec fn workspace_commit_shape(value: &str, valid: bool) -> bool {
    let bytes = value.spec_bytes();
    valid <==> ((bytes.len() == 40 || bytes.len() == 64)
        && forall |i: int| 0 <= i < bytes.len() ==> workspace_hex_byte(#[trigger] bytes[i]))
}

}
