//! Independent assertions about the lifecycle claim token.
#![feature(proc_macro_hygiene)]

#[path = "../../src/store/creation_outcomes/publication/claim_rules.rs"]
mod claim_rules;

use claim_rules::{claim_fence, claim_token, decimal_value, digits_start, valid_claim};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

proof fn seven_after_last_colon(bytes: Seq<u8>, separator: int)
    requires
        6 < separator,
        bytes.len() == separator + 2,
        bytes[0] == b'c', bytes[1] == b'l', bytes[2] == b'a',
        bytes[3] == b'i', bytes[4] == b'm', bytes[5] == b':',
        bytes[separator] == b':',
        bytes[separator + 1] == b'7',
    ensures
        valid_claim(bytes, separator),
        forall |other: int| #[trigger] valid_claim(bytes, other) ==> other == separator,
        decimal_value(bytes, digits_start(bytes, separator), bytes.len() as int) == 7,
{
    reveal_with_fuel(decimal_value, 2);
    assert(valid_claim(bytes, separator));
    assert forall |other: int| #[trigger] valid_claim(bytes, other) implies other == separator by {
        if other < separator {
            assert(bytes[separator] != b':');
        } else if other > separator {
            assert(bytes[other] == b'7');
        }
    }
}

pub fn check_claim_token(token: &[u8]) {
    let parsed = claim_token(token);
    let ghost keeps_holder_and_fence = parsed is Some ==> parsed->0.separator > 6
        && token@[parsed->0.separator as int] == b':'
        && 0 < parsed->0.fence <= i64::MAX as u64;
    let sample = [b'c', b'l', b'a', b'i', b'm', b':', b'a', b':', b'b', b':', b'7'];
    let exact = claim_token(&sample);
    let empty = claim_token(b"");
    proof {
        seven_after_last_colon(sample@, 9);
    }
    assert(keeps_holder_and_fence && exact is Some && exact->0.separator == 9 && exact->0.fence == 7 && empty is None); // checks claim_token_rule as claim-token with creation_claim_fence::check_claim_token in store::creation_outcomes::publication::claim_tests::claim_tokens_keep_original_holder_and_fence
}

pub fn check_claim_fence(token: &str) {
    let parsed = claim_fence(token);
    let allowed = claim_fence("claim:h:7");
    let denied = claim_fence("");
    proof {
        reveal_strlit("claim:h:7");
        reveal_strlit("");
        assert(vstd::utf8::is_ascii_chars("claim:h:7"@));
        vstd::utf8::is_ascii_chars_encode_utf8("claim:h:7"@);
        assert("claim:h:7".spec_bytes().len() == 9);
        assert("claim:h:7".spec_bytes() =~= seq![b'c', b'l', b'a', b'i', b'm', b':', b'h', b':', b'7']);
        assert("".spec_bytes().len() == 0) by (compute);
        seven_after_last_colon("claim:h:7".spec_bytes(), 7);
    }
    assert((parsed matches Some(value) ==> 0 < value <= i64::MAX as u64) && allowed == Some(7) && denied is None); // checks claim_fence_rule as claim-fence with creation_claim_fence::check_claim_fence in store::creation_outcomes::publication::claim_tests::claim_tokens_keep_original_holder_and_fence
}

}
