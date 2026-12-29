use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn server_name_byte(byte: u8) -> bool {
    (b'a' <= byte <= b'z') || (b'A' <= byte <= b'Z') || (b'0' <= byte <= b'9')
        || byte == b'_' || byte == b'-'
}

pub open spec fn server_name_rule(bytes: Seq<u8>, result: bool) -> bool {
    result == (1 <= bytes.len() <= 64
        && forall |i: int| 0 <= i < bytes.len() ==> server_name_byte(#[trigger] bytes[i]))
}

pub open spec fn open_completion_challenge_byte(byte: u8) -> bool {
    (65 <= byte <= 90) || (97 <= byte <= 122) || (48 <= byte <= 57)
        || byte == 95 || byte == 45
}

pub open spec fn open_completion_challenge_rule(bytes: Seq<u8>) -> bool {
    &&& 16 <= bytes.len() <= 128
    &&& forall |i: int| 0 <= i < bytes.len() ==> open_completion_challenge_byte(#[trigger] bytes[i])
}

}
