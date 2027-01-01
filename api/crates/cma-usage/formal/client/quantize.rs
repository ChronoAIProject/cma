use cma_usage::scaled_half_even_bits;
use vstd::prelude::*;

verus! {

pub fn check_scaled_half_even_bits(bits: u64) {
    let zero_scale = scaled_half_even_bits(bits, 0);
    assert(zero_scale.is_none());

    let signed_zero = scaled_half_even_bits(0x8000_0000_0000_0000, 1000);
    assert(signed_zero == Some(0)); // checks scaled_half_even_bits_rule as scaled_half_even_bits with check_scaled_half_even_bits in sandbox_usage_evidence::quantize_tests::zero_subnormal_and_tiny_values_round_without_lossy_casts
    let negative_subnormal = scaled_half_even_bits(0x8000_0000_0000_0001, 1);
    assert(negative_subnormal.is_none());
    let infinity = scaled_half_even_bits(0x7ff0_0000_0000_0000, 1);
    assert(infinity.is_none());
    let nan = scaled_half_even_bits(0x7ff8_0000_0000_0000, 1);
    assert(nan.is_none());
    let huge = scaled_half_even_bits(0x7fef_ffff_ffff_ffff, 1);
    assert(huge.is_none() || huge.unwrap() as int
        == (9_007_199_254_740_991int * vstd::arithmetic::power2::pow2(971)));
    proof {
        use vstd::arithmetic::power2::{lemma2_to64, lemma_pow2_adds, lemma_pow2_strictly_increases, pow2};
        lemma2_to64();
        lemma_pow2_adds(64, 64);
        lemma_pow2_strictly_increases(128, 971);
        assert(9_007_199_254_740_991int * pow2(971) as int > u128::MAX) by (nonlinear_arith)
            requires pow2(971) > u128::MAX;
    }
    assert(huge.is_none());
}

// The numbers of each example are worked out on their own, so that the proof does not depend on the order of the solver's steps.
pub fn check_ties_round_to_even() {
    proof {
        use vstd::arithmetic::power2::{lemma2_to64, lemma_pow2_adds, pow2};
        lemma2_to64();
        lemma_pow2_adds(32, 16);
        lemma_pow2_adds(48, 2);
        lemma_pow2_adds(50, 1);
        assert(pow2(51) == 2_251_799_813_685_248);
    }
    let low_bits = 0x4004_0000_0000_0000u64;
    assert(low_bits as int / 4_503_599_627_370_496 % 2048 == 1024) by (compute);
    assert(low_bits as int % 4_503_599_627_370_496 == 1_125_899_906_842_624) by (compute);
    assert(5_629_499_534_213_120int * 1 == 5_629_499_534_213_120int) by (compute);
    assert(5_629_499_534_213_120int / 2_251_799_813_685_248 == 2) by (compute);
    assert(5_629_499_534_213_120int % 2_251_799_813_685_248 == 1_125_899_906_842_624) by (compute);
    let tie_down = scaled_half_even_bits(low_bits, 1);
    assert(tie_down == Some(2));
    let high_bits = 0x400c_0000_0000_0000u64;
    assert(high_bits as int / 4_503_599_627_370_496 % 2048 == 1024) by (compute);
    assert(high_bits as int % 4_503_599_627_370_496 == 3_377_699_720_527_872) by (compute);
    assert(7_881_299_347_898_368int * 1 == 7_881_299_347_898_368int) by (compute);
    assert(7_881_299_347_898_368int / 2_251_799_813_685_248 == 3) by (compute);
    assert(7_881_299_347_898_368int % 2_251_799_813_685_248 == 1_125_899_906_842_624) by (compute);
    let tie_up = scaled_half_even_bits(high_bits, 1);
    assert(tie_up == Some(4));
}

pub fn check_whole_value_is_exact() {
    proof { vstd::arithmetic::power2::lemma2_to64(); }
    let whole_bits = 0x4330_0000_0000_0001u64;
    assert(whole_bits as int / 4_503_599_627_370_496 % 2048 == 1075) by (compute);
    assert(whole_bits as int % 4_503_599_627_370_496 == 1) by (compute);
    assert(4_503_599_627_370_497int * 3 == 13_510_798_882_111_491int) by (compute);
    assert(13_510_798_882_111_491int * vstd::arithmetic::power2::pow2(0) == 13_510_798_882_111_491int) by (nonlinear_arith)
        requires vstd::arithmetic::power2::pow2(0) == 1;
    let whole = scaled_half_even_bits(whole_bits, 3);
    assert(whole.is_some());
    assert(whole.unwrap() == 13_510_798_882_111_491);
}

}
