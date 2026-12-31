use cma_agent_manager::{
    backup_limit_width, bounded_usize, bounded_usize_setting, positive_u32_setting,
    positive_u32_value, unsigned_value, UnsignedRefusal,
};
use vstd::prelude::*;

verus! {

pub fn check_positive(value: u64, minimum: u32) {
    let result = positive_u32_value(value, minimum);
    let ghost claim = match result {
        Ok(count) => count != 0 && count >= minimum && count as int == value as int,
        Err(UnsignedRefusal::OutsideRange) => (value as int) < minimum as int || value > 4_294_967_295,
        Err(UnsignedRefusal::Zero) => value == 0 && minimum == 0,
        Err(UnsignedRefusal::Unrepresentable) => false,
    };
    assert(claim); // checks positive_u32_rule as positive_u32_rule with scalar_width_client::check_positive in scalar_boundary::configuration_scalar_boundaries
    let largest = positive_u32_value(4_294_967_295, 0);
    let out_of_range = positive_u32_value(4_294_967_296, 0);
    let zero = positive_u32_value(0, 0);
    assert(largest == Ok(u32::MAX));
    assert(out_of_range == Err(UnsignedRefusal::OutsideRange) && zero == Err(UnsignedRefusal::Zero));
}

pub fn check_usize(value: u64, min: usize, max: usize) {
    let result = bounded_usize(value, min, max);
    let ghost claim = match result {
        Ok(count) => min <= count <= max && count as int == value as int,
        Err(UnsignedRefusal::OutsideRange) => value as int <= usize::MAX as int
            && ((value as int) < min as int || value as int > max as int),
        Err(UnsignedRefusal::Unrepresentable) => value as int > usize::MAX as int,
        Err(UnsignedRefusal::Zero) => false,
    };
    assert(claim); // checks bounded_usize_rule as bounded_usize_rule with scalar_width_client::check_usize in scalar_boundary::configuration_scalar_boundaries
    let zero = bounded_usize(0, 0, 0);
    let max = bounded_usize(7, 2, 7);
    let refused = bounded_usize(8, 2, 7);
    assert(zero == Ok(0usize) && max == Ok(7usize) && refused == Err(UnsignedRefusal::OutsideRange));
}

pub fn check_backup_width(value: u64) {
    let result = backup_limit_width(value);
    assert(match result { None => value > 65_535, Some(n) => n as int == value as int }); // checks backup_limit_width_rule as backup_limit_width_rule with scalar_width_client::check_backup_width in scalar_boundary::configuration_scalar_boundaries
    let zero = backup_limit_width(0);
    let max = backup_limit_width(65_535);
    let refused = backup_limit_width(65_536);
    assert(zero == Some(0u16) && max == Some(65_535u16) && refused is None);
}

pub fn check_positive_setting() {
    let plus_one: &[u8] = &[b'+', b'1'];
    let sign_only: &[u8] = &[b'+'];
    let accepted = positive_u32_setting(plus_one, 1);
    let refused = positive_u32_setting(sign_only, 1);
    proof {
        assert(plus_one@ =~= seq![43u8, 49]);
        assert(sign_only@ =~= seq![43u8]);
        assert(unsigned_value(plus_one@, 1, 2) == 1) by (compute);
    }
    assert(accepted == Ok(1u32) && refused == Err(UnsignedRefusal::Unrepresentable)); // checks positive_u32_setting_rule as positive_u32_setting_rule with scalar_width_client::check_positive_setting in scalar_boundary::configuration_scalar_boundaries
}

pub fn check_usize_setting() {
    let padded: &[u8] = &[b'+', b'0', b'0', b'0', b'5'];
    let double_sign: &[u8] = &[b'+', b'+', b'5'];
    let accepted = bounded_usize_setting(padded, 5, 5);
    let refused = bounded_usize_setting(double_sign, 0, 9);
    proof {
        assert(padded@ =~= seq![43u8, 48, 48, 48, 53]);
        assert(double_sign@ =~= seq![43u8, 43, 53]);
        assert(unsigned_value(padded@, 1, 5) == 5) by (compute);
    }
    assert(accepted == Ok(5usize) && refused == Err(UnsignedRefusal::Unrepresentable)); // checks bounded_usize_setting_rule as bounded_usize_setting_rule with scalar_width_client::check_usize_setting in scalar_boundary::configuration_scalar_boundaries
}
}
