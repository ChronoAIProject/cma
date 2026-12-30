use cma_operation_runner::agent_ownership::receiver_binding::{
    receiver_confirmation_prefix_complete, receiver_identity_prefix,
};

verus! {

pub fn check_receiver_identity_prefix() {
    let byte_len = 0x0102_0304_0506_0708u64;
    let bytes = receiver_identity_prefix(byte_len);
    let ghost first = bytes@[0];
    let ghost second = bytes@[1];
    let ghost third = bytes@[2];
    let ghost fourth = bytes@[3];
    let ghost fifth = bytes@[4];
    let ghost sixth = bytes@[5];
    let ghost seventh = bytes@[6];
    let ghost eighth = bytes@[7];
    assert((((first as u64) << 56)
        | ((second as u64) << 48) | ((third as u64) << 40) | ((fourth as u64) << 32)
        | ((fifth as u64) << 24) | ((sixth as u64) << 16) | ((seventh as u64) << 8)
        | (eighth as u64)) == 0x0102_0304_0506_0708u64
        ==> (first == 1u8 && second == 2u8 && third == 3u8 && fourth == 4u8
            && fifth == 5u8 && sixth == 6u8 && seventh == 7u8 && eighth == 8u8))
        by (bit_vector);
    assert(receiver_identity_prefix_literal(bytes)); // checks receiver_identity_prefix_result with check_receiver_identity_prefix in receiver_binding::receiver_identity_prefix_uses_eight_big_endian_bytes
}

pub open spec fn receiver_identity_prefix_literal(bytes: [u8; 8]) -> bool {
    bytes@[0] == 1 && bytes@[1] == 2 && bytes@[2] == 3 && bytes@[3] == 4
        && bytes@[4] == 5 && bytes@[5] == 6 && bytes@[6] == 7 && bytes@[7] == 8
}

pub fn check_receiver_confirmation_prefix() {
    let partial = receiver_confirmation_prefix_complete(1, 2);
    assert(!partial); // checks receiver_confirmation_prefix_result with check_receiver_confirmation_prefix in receiver_binding::receiver_binding_preserves_registry_order_and_acknowledgements
    let complete = receiver_confirmation_prefix_complete(2, 2);
    assert(complete);
}

}
