// formal: open — Prove the IEEE-754 bit decoding, scaling and overflow decisions before calling round_half_even. | measured_quantities_round_binary_half_ties_to_even
pub(super) fn scaled_half_even(value: f64, scale: u32) -> Option<u128> {
    if !value.is_finite() || value < 0.0 || scale == 0 {
        return None;
    }
    let bits = value.to_bits();
    let biased = ((bits >> 52) & 0x7ff) as i32;
    let fraction = bits & ((1_u64 << 52) - 1);
    let (significand, exponent) = if biased == 0 {
        (fraction, -1074)
    } else {
        (fraction | (1_u64 << 52), biased - 1023 - 52)
    };
    let numerator = u128::from(significand).checked_mul(u128::from(scale))?;
    if numerator == 0 {
        return Some(0);
    }
    if exponent >= 0 {
        let shift = exponent as u32;
        if shift >= 128 || numerator > (u128::MAX >> shift) {
            return None;
        }
        return Some(numerator << shift);
    }
    // A binary64 significand is at most 53 bits and scale is at most 32 bits.
    crate::rules::round_half_even(numerator, (-exponent) as u32)
}
