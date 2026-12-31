use cma_types::ids::validation::{byte_prefix, hex_prefix, id_bytes, lower_hex};
use vstd::prelude::*;

verus! {
    pub fn check_id_bytes(value: &[u8], prefix: &[u8]) {
        let result = id_bytes(value, prefix);
        let known = [
            100u8, 111u8, 99u8, 95u8, 48u8, 48u8, 48u8, 48u8, 48u8,
            48u8, 48u8, 48u8, 48u8, 48u8, 48u8, 48u8, 48u8, 48u8,
            48u8, 48u8, 48u8, 48u8, 48u8, 48u8, 48u8, 48u8, 48u8,
            48u8, 48u8, 48u8, 48u8, 48u8, 48u8, 48u8, 48u8, 48u8,
        ];
        assert(hex_prefix(known@.subrange(4, 36), 32));
        let valid = id_bytes(&known, &[100u8, 111u8, 99u8, 95u8]);
        let wrong_prefix = id_bytes(&known, &[100u8, 99u8, 109u8, 95u8]);
        let short = id_bytes(&[100u8, 111u8, 99u8, 95u8, 48u8], &[100u8, 111u8, 99u8, 95u8]);
        assert(valid && !wrong_prefix && !short // checks id_bytes_result with id_validation_client::check_id_bytes in checks::id_validation::id_bytes_boundary
            && (result ==> value@.len() == prefix@.len() + 32));
    }

    pub fn check_prefix(value: &[u8], prefix: &[u8]) {
        let result = byte_prefix(value, prefix);
        let matching = byte_prefix(&[97u8, 98u8], &[97u8]);
        let different = byte_prefix(&[97u8, 98u8], &[97u8, 99u8]);
        assert(matching && !different // checks prefix_result with id_validation_client::check_prefix in checks::id_validation::prefix_boundary
            && (result ==> value@.len() >= prefix@.len()
                && forall |i: int| 0 <= i < prefix@.len()
                    ==> #[trigger] value@[i] == #[trigger] prefix@[i]));
    }

    pub fn check_hex(value: &[u8], width: usize) {
        let result = lower_hex(value, width);
        let matching = lower_hex(&[97u8, 48u8, 102u8], 3);
        let uppercase = lower_hex(&[65u8, 48u8, 102u8], 3);
        let wrong_width = lower_hex(&[97u8, 48u8, 102u8], 4);
        assert(matching && !uppercase && !wrong_width // checks hex_result with id_validation_client::check_hex in checks::id_validation::hex_boundary
            && (result ==> value@.len() == width
                && forall |i: int| 0 <= i < width
                    ==> 48 <= #[trigger] value@[i] <= 57 || 97 <= value@[i] <= 102));
    }
}
