#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("quantize_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const FRACTION_UNIT: u64 = 4_503_599_627_370_496;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const SIGN_BIT: u64 = 9_223_372_036_854_775_808;

// formal: core — Project the IEEE-754 input via f64::to_bits. | sandbox_usage_evidence::quantize::scaled_half_even_bits
pub(super) fn scaled_half_even(value: f64, scale: u32) -> Option<u128> {
    scaled_half_even_bits(value.to_bits(), scale)
}

/// Quantize the exact binary64 value encoded by the bits.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures scaled_half_even_bits_rule(bits, scale, result)
))]
pub fn scaled_half_even_bits(bits: u64, scale: u32) -> Option<u128> {
    let biased = (bits / FRACTION_UNIT % 2048) as i32;
    let fraction = bits % FRACTION_UNIT;
    if scale == 0 || bits > SIGN_BIT || biased == 2047 {
        return None;
    }
    let (significand, exponent) = if biased == 0 {
        (fraction, -1074)
    } else {
        (FRACTION_UNIT + fraction, biased - 1075)
    };

    // A binary64 significand is at most 53 bits and scale is at most 32 bits.
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert((significand as int) * scale < 38_685_626_227_668_133_590_597_632)
            by (nonlinear_arith)
            requires
                0 <= significand < 9_007_199_254_740_992,
                0 <= scale < 4_294_967_296;
    }
    let numerator = u128::from(significand) * u128::from(scale);
    if numerator == 0 {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(significand == 0) by (nonlinear_arith)
                requires 0 <= significand, 0 < scale, numerator as int == significand as int * scale,
                    numerator == 0;
            assert(exponent == -1074);
        }
        return Some(0);
    }
    if exponent >= 0 {
        let shift = exponent as u32;
        if shift >= 128 {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                use vstd::arithmetic::power2::{lemma2_to64, lemma_pow2_adds, lemma_pow2_strictly_increases, pow2};
                lemma2_to64();
                lemma_pow2_adds(64, 64);
                if shift > 128 {
                    lemma_pow2_strictly_increases(128, shift as nat);
                }
                assert(numerator as int * pow2(shift as nat) as int > u128::MAX) by (nonlinear_arith)
                    requires numerator > 0, pow2(shift as nat) > u128::MAX;
            }
            return None;
        }
        let max_numerator = u128::MAX >> shift;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            use vstd::arithmetic::div_mod::{lemma_fundamental_div_mod, lemma_mod_bound};
            vstd::bits::lemma_u128_pow2_no_overflow(shift as nat);
            vstd::bits::lemma_u128_shr_is_div(u128::MAX, shift as u128);
            let unit = vstd::arithmetic::power2::pow2(shift as nat) as int;
            lemma_fundamental_div_mod(u128::MAX as int, unit);
            lemma_mod_bound(u128::MAX as int, unit);
            let remainder = u128::MAX as int % unit;
            assert((numerator > max_numerator) <==> (numerator as int * unit > u128::MAX))
                by (nonlinear_arith)
                requires
                    0 < unit, 0 <= remainder < unit,
                    u128::MAX as int == max_numerator as int * unit + remainder;
        }
        if numerator > max_numerator {
            return None;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            vstd::bits::lemma_u128_shl_is_mul(numerator, shift as u128);
        }
        return Some(numerator << shift);
    }
    crate::rules::round_half_even(numerator, (-exponent) as u32)
}
