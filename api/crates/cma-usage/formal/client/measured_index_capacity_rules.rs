use cma_usage::measured_index_capacity_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_partition() {
    let pair = measured_index_partition(255, 130);
    assert(pair == (63u8, 2u8)); // checks measured_index_partition_rule as measured_index_partition with measured_index_capacity_rules::check_partition in measured_index_boundary::permit_directory_keeps_exact_slots_and_capacity
}

pub fn check_segment_bit() {
    let first = measured_index_segment_bit(0);
    let high = measured_index_segment_bit(63);
    let outside = measured_index_segment_bit(64);
    assert(1u64 << 0u8 == 1u64) by(bit_vector);
    assert(1u64 << 63u8 == 0x8000_0000_0000_0000u64) by(bit_vector);
    assert(first == Some(1u64) && high == Some(0x8000_0000_0000_0000u64) && outside.is_none()); // checks measured_index_segment_bit_rule as measured_index_segment_bit with measured_index_capacity_rules::check_segment_bit in measured_index_boundary::permit_directory_keeps_exact_slots_and_capacity
}

pub fn check_register_permit() {
    let new = measured_index_register_permit(5, 1);
    let repeat = measured_index_register_permit(5, 2);
    let outside = measured_index_register_permit(5, 64);
    assert((5u64 & (1u64 << 1u8)) == 0 && (5u64 | (1u64 << 1u8)) == 7) by(bit_vector);
    assert((5u64 & (1u64 << 2u8)) == 4) by(bit_vector);
    assert(new == Some(7u64) && repeat.is_none() && outside.is_none()); // checks measured_index_register_permit_rule as measured_index_register_permit with measured_index_capacity_rules::check_register_permit in measured_index_boundary::permit_directory_keeps_exact_slots_and_capacity
}

pub fn check_select_permit() {
    let free = measured_index_select_permit(0, 63, None, 32);
    let spend = measured_index_select_permit(4, 2, Some(31), 32);
    let full = measured_index_select_permit(4, 2, Some(32), 32);
    let missing = measured_index_select_permit(4, 2, None, 32);
    let out_of_range = measured_index_select_permit(4, 64, None, 32);
    assert((0u64 & (1u64 << 63u8)) == 0) by(bit_vector);
    assert((4u64 & (1u64 << 2u8)) == 4) by(bit_vector);
    assert((free matches Ok(Some(IndexedPermit::Register(id))) && id == 63u8) // checks measured_index_select_permit_rule as measured_index_select_permit with measured_index_capacity_rules::check_select_permit in measured_index_boundary::permit_directory_keeps_exact_slots_and_capacity
        && (spend matches Ok(Some(IndexedPermit::Spend { segment, used })) && segment == 2u8 && used == 31usize)
        && (full matches Ok(None)) && missing is Err && out_of_range is Err);
}

pub fn check_usage_row() {
    let full = measured_index_usage_row(4, 2, 32, 32);
    let empty = measured_index_usage_row(4, 2, 0, 32);
    let unexpected = measured_index_usage_row(4, 1, 31, 32);
    let outside = measured_index_usage_row(4, 64, 32, 32);
    assert((4u64 & (1u64 << 2u8)) == 4 && (4u64 & (1u64 << 1u8)) == 0) by(bit_vector);
    assert(full && !empty && !unexpected && !outside); // checks measured_index_usage_row_rule as measured_index_usage_row with measured_index_capacity_rules::check_usage_row in measured_index_boundary::permit_directory_keeps_exact_slots_and_capacity
}

pub fn check_complete_usage() {
    let actual: [(u8, usize); 2] = [(0, 11), (2, 32)];
    let missing: [(u8, usize); 1] = [(2, 32)];
    let wrong: [(u8, usize); 2] = [(0, 11), (1, 32)];
    let duplicate: [(u8, usize); 2] = [(0, 11), (0, 32)];
    let complete = measured_index_usage_matches(5, &actual, 32);
    let incomplete = measured_index_usage_matches(5, &missing, 32);
    let unexpected = measured_index_usage_matches(5, &wrong, 32);
    let repeated = measured_index_usage_matches(5, &duplicate, 32);
    proof {
        reveal_with_fuel(measured_index_remaining, 4);
        assert(actual@ =~= seq![(0u8, 11usize), (2u8, 32usize)]);
        assert(missing@ =~= seq![(2u8, 32usize)]);
        assert(wrong@ =~= seq![(0u8, 11usize), (1u8, 32usize)]);
        assert(duplicate@ =~= seq![(0u8, 11usize), (0u8, 32usize)]);
        assert((5u64 & (1u64 << 0u8)) != 0 && (4u64 & (1u64 << 2u8)) != 0) by(bit_vector);
        assert((4u64 & (1u64 << 1u8)) == 0 && (4u64 & (1u64 << 0u8)) == 0) by(bit_vector);
        assert((5u64 & !(1u64 << 0u8)) == 4 && (5u64 & !(1u64 << 2u8)) == 1
            && (4u64 & !(1u64 << 2u8)) == 0) by(bit_vector);
        assert(actual@.take(0) =~= Seq::<(u8, usize)>::empty());
        assert(actual@.take(1) =~= seq![(0u8, 11usize)]);
        assert(wrong@.take(1) =~= seq![(0u8, 11usize)]);
        assert(duplicate@.take(1) =~= seq![(0u8, 11usize)]);
        assert forall |i: int| 0 <= i < actual@.len() implies
            (#[trigger] actual@[i]).0 < 64
                && (measured_index_remaining(5, actual@.take(i)) & (1u64 << actual@[i].0)) != 0
                && 1 <= actual@[i].1 <= 32 by {
            assert(i == 0 || i == 1);
        }
        assert(measured_index_remaining(5, actual@) == 0);
        assert(measured_index_remaining(5, missing@) == 1);
    }
    assert(complete && !incomplete && !unexpected && !repeated); // checks measured_index_usage_matches_rule as measured_index_usage_matches with measured_index_capacity_rules::check_complete_usage in measured_index_boundary::permit_directory_keeps_exact_slots_and_capacity
}

pub fn check_first_permit() {
    let unregistered = [None; 64];
    let at_offset = measured_index_first_permit(0, 63, &unregistered, 32);
    let impossible = measured_index_first_permit(0, 64, &unregistered, 32);
    proof {
        assert(unregistered@[63] == None);
        assert(0u64 & (1u64 << 63u8) == 0) by(bit_vector);
        assert forall |distance: int| 0 < distance < 64 implies
            !(#[trigger] measured_index_full_permit_prefix(0, 63, &unregistered, 32, distance)) by {
            assert(measured_index_slot(63, 0) == 63);
        }
        assert(!measured_index_full_permit_prefix(0, 63, &unregistered, 32, 64));
    }
    assert((at_offset matches Ok(Some(IndexedPermit::Register(id))) && id == 63u8) // checks measured_index_first_permit_rule as measured_index_first_permit with measured_index_capacity_rules::check_first_permit in measured_index_boundary::permit_directory_keeps_exact_slots_and_capacity
        && impossible is Err);
}

pub fn check_day_count() {
    let exact = measured_index_day_count(4096, 4096);
    let over = measured_index_day_count(4097, 4096);
    assert(exact && !over); // checks measured_index_day_count_rule as measured_index_day_count with measured_index_capacity_rules::check_day_count in measured_index_boundary::day_directory_preserves_the_calendar_and_capacity
}

pub fn check_day_admission() {
    let invalid = measured_index_day_admission(4097, 4096, true);
    let retained = measured_index_day_admission(4096, 4096, true);
    let full = measured_index_day_admission(4096, 4096, false);
    let free = measured_index_day_admission(4095, 4096, false);
    assert(invalid is Invalid && retained is Retained && full is Full && free is Register); // checks measured_index_day_admission_rule as measured_index_day_admission with measured_index_capacity_rules::check_day_admission in measured_index_boundary::day_directory_preserves_the_calendar_and_capacity
}

pub fn check_observed_days() {
    let expected = [3u64, 7u64];
    let equal = [3u64, 7u64];
    let wrong = [3u64, 8u64];
    let same = measured_index_days_match(&expected, &equal, 2);
    let over = measured_index_days_match(&expected, &equal, 1);
    let different = measured_index_days_match(&expected, &wrong, 2);
    proof {
        assert(expected@ =~= equal@);
    }
    assert(same && !over && !different); // checks measured_index_days_match_rule as measured_index_days_match with measured_index_capacity_rules::check_observed_days in measured_index_boundary::day_directory_preserves_the_calendar_and_capacity
}
}
