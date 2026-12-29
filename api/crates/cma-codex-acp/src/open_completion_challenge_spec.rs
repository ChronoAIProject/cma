use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn open_completion_challenge_byte(byte: u8) -> bool {
    (65 <= byte <= 90) || (97 <= byte <= 122) || (48 <= byte <= 57)
        || byte == 95 || byte == 45
}

pub open spec fn open_completion_challenge_rule(bytes: Seq<u8>) -> bool {
    &&& 16 <= bytes.len() <= 128
    &&& forall |i: int| 0 <= i < bytes.len() ==> open_completion_challenge_byte(#[trigger] bytes[i])
}

}
