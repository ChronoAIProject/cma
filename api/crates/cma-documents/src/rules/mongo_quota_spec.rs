verus! {
pub open spec fn grant_retry_scale(attempt: u32) -> int {
    if attempt == 1 { 2 } else if attempt == 2 { 4 } else if attempt == 3 { 8 } else { 16 }
}

pub open spec fn grant_retry_divisor(attempt: u32) -> u64 {
    if attempt == 1 { 9_223_372_036_854_775_808 }
    else if attempt == 2 { 4_611_686_018_427_387_904 }
    else if attempt == 3 { 2_305_843_009_213_693_952 }
    else { 1_152_921_504_606_846_976 }
}

pub open spec fn grant_retry_delay_result(attempt: u32, seed: u64, result: Option<u64>) -> bool {
    if 1 <= attempt && attempt <= 4 {
        let scale = grant_retry_scale(attempt);
        // Rotate the high bits into the low nibble beside the retained low bits.
        let high_bits = seed as int / (grant_retry_divisor(attempt) as int);
        let low_bits = (seed as int % (16int / scale)) * scale;
        result is Some && result->Some_0 as int == 5 * scale + high_bits + low_bits
    } else {
        result is None
    }
}
}
