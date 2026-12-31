#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_retry_delay_rule(attempt, result)))]
pub fn admission_retry_delay(attempt: usize) -> Option<u64> {
    if attempt == 0 {
        None
    } else if attempt >= 6 {
        Some(32)
    } else {
        let exponent = (attempt - 1) as u32;
        let millis = 1u64 << exponent;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(
                (exponent == 0 ==> millis == 1u64) &&
                (exponent == 1 ==> millis == 2u64) &&
                (exponent == 2 ==> millis == 4u64) &&
                (exponent == 3 ==> millis == 8u64) &&
                (exponent == 4 ==> millis == 16u64)
            ) by (bit_vector) requires millis == 1u64 << exponent;
        }
        Some(millis)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_retry_detail_rule(last, result)))]
pub fn admission_retry_detail(last: Option<&str>) -> &str {
    match last {
        Some(detail) => detail,
        None => "no driver result",
    }
}
