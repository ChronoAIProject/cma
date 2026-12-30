use vstd::arithmetic::power2::pow2;

verus! {

pub open spec fn scaled_half_even_bits_rule(bits: u64, scale: u32, result: Option<u128>) -> bool {
    let exponent_field = bits as int / 4_503_599_627_370_496 % 2048;
    let fraction = bits as int % 4_503_599_627_370_496;
    let magnitude = bits as int % 9_223_372_036_854_775_808;
    let signed_negative = bits >= 9_223_372_036_854_775_808 && magnitude != 0;
    if scale == 0 || signed_negative || exponent_field == 2047 {
        result.is_none()
    } else {
        let exponent = (if exponent_field == 0 { 1 } else { exponent_field }) - 1075;
        let significand = fraction + (if exponent_field == 0 { 0int } else { 4_503_599_627_370_496int });
        let numerator = significand * scale;
        if exponent < 0 {
            crate::rules::round_half_even_rule(numerator as u128, (-exponent) as u32, result)
        } else {
            let exact = numerator * pow2(exponent as nat);
            match result {
                Some(quantity) => quantity == exact,
                None => exact > u128::MAX,
            }
        }
    }
}

}
