verus! {

/// The bytes of `/` and `\`.
pub open spec fn path_separator(byte: u8) -> bool {
    byte == 47 || byte == 92
}

pub open spec fn bare_file_name_rule(name: &str, kept: &str) -> bool {
    let bytes = vstd::utf8::encode_utf8(name@);
    let bare = forall |i: int| 0 <= i < bytes.len() ==> !path_separator(#[trigger] bytes[i]);
    if bare { kept@ == name@ } else { kept@ == ""@ }
}

} // verus!
