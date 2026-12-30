verus! {

pub open spec fn receiver_identity_prefix_result(byte_len: u64, bytes: [u8; 8]) -> bool {
    (((bytes@[0] as u64) << 56)
        | ((bytes@[1] as u64) << 48)
        | ((bytes@[2] as u64) << 40)
        | ((bytes@[3] as u64) << 32)
        | ((bytes@[4] as u64) << 24)
        | ((bytes@[5] as u64) << 16)
        | ((bytes@[6] as u64) << 8)
        | (bytes@[7] as u64)) == byte_len
}

pub open spec fn receiver_confirmation_prefix_result(
    confirmed_count: usize, registered_count: usize, complete: bool,
) -> bool {
    !complete <==> confirmed_count < registered_count || confirmed_count > registered_count
}

}
