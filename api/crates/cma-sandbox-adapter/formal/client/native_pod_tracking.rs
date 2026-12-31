use vstd::prelude::*;

verus! {

pub fn check_native_name_hash(name: &str) {
    use cma_sandbox_adapter::pods::{
        name_hash, tracking_hash_text, tracking_hex_digit, tracking_hex_places,
        tracking_name_hash,
    };
    use vstd::string::StringSliceAdditionalSpecFns;
    let computed = name_hash(name);
    proof {
        reveal_strlit("");
        reveal_strlit("811c9dc5");
        assert(""@ =~= Seq::<char>::empty());
        assert(vstd::utf8::encode_utf8(""@) =~= Seq::<u8>::empty()) by (compute);
        assert("811c9dc5"@ =~= seq!['8', '1', '1', 'c', '9', 'd', 'c', '5']);
        let ghost empty_hash = tracking_name_hash(Seq::<u8>::empty());
        assert(empty_hash == 2_166_136_261u32);
        let ghost digits = tracking_hash_text(empty_hash);
        assert(tracking_hex_places()[0] == 268435456u32);
        assert((2_166_136_261int / 268435456int) % 16 == 8) by (compute);
        assert(tracking_hex_digit(8) == '8');
        assert(digits[0] == '8');
        assert(tracking_hex_places()[1] == 16777216u32);
        assert((2_166_136_261int / 16777216int) % 16 == 1) by (compute);
        assert(tracking_hex_digit(1) == '1');
        assert(digits[1] == '1');
        assert(tracking_hex_places()[2] == 1048576u32);
        assert((2_166_136_261int / 1048576int) % 16 == 1) by (compute);
        assert(tracking_hex_digit(1) == '1');
        assert(digits[2] == '1');
        assert(tracking_hex_places()[3] == 65536u32);
        assert((2_166_136_261int / 65536int) % 16 == 12) by (compute);
        assert(tracking_hex_digit(12) == 'c');
        assert(digits[3] == 'c');
        assert(tracking_hex_places()[4] == 4096u32);
        assert((2_166_136_261int / 4096int) % 16 == 9) by (compute);
        assert(tracking_hex_digit(9) == '9');
        assert(digits[4] == '9');
        assert(tracking_hex_places()[5] == 256u32);
        assert((2_166_136_261int / 256int) % 16 == 13) by (compute);
        assert(tracking_hex_digit(13) == 'd');
        assert(digits[5] == 'd');
        assert(tracking_hex_places()[6] == 16u32);
        assert((2_166_136_261int / 16int) % 16 == 12) by (compute);
        assert(tracking_hex_digit(12) == 'c');
        assert(digits[6] == 'c');
        assert(tracking_hex_places()[7] == 1u32);
        assert((2_166_136_261int / 1int) % 16 == 5) by (compute);
        assert(tracking_hex_digit(5) == '5');
        assert(digits[7] == '5');
        assert(digits =~= "811c9dc5"@);
    }
    assert(computed@.len() == 8);
    let empty = name_hash("");
    assert(empty@ == "811c9dc5"@); // checks tracking_name_hash_rule with native_pod_tracking::check_native_name_hash in provider_tracking_hash_is_canonical_lowercase_with_leading_zeroes
}

}
