use std::cmp::Ordering;

use cma_sandbox_adapter::{
    archive_attribute_order, archive_byte_order, attribute_slot_available, bounded_attribute_bytes,
    exact_attribute_read, next_attribute_name,
};
use vstd::prelude::*;

verus! {

pub fn check_archive_attribute_bytes(used: usize, observed: isize) {
    let result = bounded_attribute_bytes(used, observed);
    let ghost exact = match result {
        Some((read, total)) => read as int == observed as int && total >= read
            && total as int - read as int == used as int && total < 1_048_577,
        None => observed < 0 || used as int + observed as int > 1_048_576,
    };
    assert(exact); // checks archive_attribute_bytes_rule with archive_attributes::check_archive_attribute_bytes in archive_attributes::archive_attribute_bounds_preserve_exact_observations
    let last = bounded_attribute_bytes(1_048_575, 1);
    let excessive = bounded_attribute_bytes(1_048_576, 1);
    let failed = bounded_attribute_bytes(0, -1);
    assert(last == Some((1, 1_048_576)) && excessive.is_none() && failed.is_none());
}

pub fn check_archive_attribute_count(count: usize) {
    let available = attribute_slot_available(count);
    assert(!available == (count >= 128)); // checks archive_attribute_count_rule with archive_attributes::check_archive_attribute_count in archive_attributes::archive_attribute_bounds_preserve_exact_observations
    let last = attribute_slot_available(127);
    let full = attribute_slot_available(128);
    assert(last && !full);
}

pub fn check_archive_attribute_read(expected: usize, actual: isize) {
    let exact = exact_attribute_read(expected, actual);
    assert(!exact == ((actual as int) < (expected as int) || (actual as int) > (expected as int))); // checks archive_attribute_read_rule with archive_attributes::check_archive_attribute_read in archive_attributes::archive_attribute_bounds_preserve_exact_observations
    let equal = exact_attribute_read(2, 2);
    let truncated = exact_attribute_read(2, 1);
    let failed = exact_attribute_read(0, -1);
    assert(equal && !truncated && !failed);
}

pub fn check_archive_byte_order(
    left: &[u8], right: &[u8], different_at: usize,
)
    requires
        different_at < left.len() && different_at < right.len(),
        forall |i: int| 0 <= i < different_at ==> #[trigger] left@[i] == right@[i],
        left@[different_at as int] != right@[different_at as int],
{
    let order = archive_byte_order(left, right);
    let ghost expected = if left@[different_at as int] < right@[different_at as int] {
        Ordering::Less
    } else {
        Ordering::Greater
    };
    assert(order == expected) by { // checks archive_byte_order_rule with archive_attributes::check_archive_byte_order in archive_attributes::archive_attribute_order_preserves_encoded_pairs
        assert forall |i: int| 0 <= i < different_at implies #[trigger] right@[i] == left@[i] by {};
    };

    let empty: [u8; 0] = [];
    let high = [255u8];
    let low = [128u8];
    let equal = archive_byte_order(&high, &high);
    let prefix = archive_byte_order(&empty, &high);
    let unequal = archive_byte_order(&high, &low);
    assert(equal == Ordering::Equal && prefix == Ordering::Less && unequal == Ordering::Greater);
}

pub fn check_archive_attribute_order(name: &[u8], lower: &[u8], higher: &[u8])
    requires lower@ == seq![b'a'], higher@ == seq![b'z'],
{
    let by_name = archive_attribute_order(lower, higher, higher, lower);
    let by_value = archive_attribute_order(name, higher, name, lower);
    let exact = archive_attribute_order(name, lower, name, lower);
    proof {
        assert(lower@.len() == 1 && higher@.len() == 1);
        assert(lower@[0] == b'a' && higher@[0] == b'z');
        assert(lower@ != higher@);
        assert(!(exists |i: int| 0 <= i < 1 && #[trigger] higher@[i] < lower@[i])) by {
            assert(higher@[0] > lower@[0]);
        };
    }
    assert(by_name == Ordering::Less && by_value == Ordering::Greater && exact == Ordering::Equal); // checks archive_attribute_order_rule with archive_attributes::check_archive_attribute_order in archive_attributes::archive_attribute_order_preserves_encoded_pairs
}

pub fn check_archive_attribute_name(names: &[u8], from: usize) {
    let result = next_attribute_name(names, from);
    let ghost valid = match result {
        Some((start, end)) => from <= start < end <= names@.len()
            && (!exists |i: int| from <= i < start && #[trigger] names@[i] != 0)
            && (!exists |i: int| start <= i < end && #[trigger] names@[i] == 0)
            && (end == names@.len() || names@[end as int] == 0),
        None => !exists |i: int| from <= i < names@.len() && #[trigger] names@[i] != 0,
    };
    assert(valid); // checks archive_attribute_name_rule with archive_attributes::check_archive_attribute_name in archive_attributes::archive_attribute_names_preserve_list_order

    let observed = [0u8, b'a', b'b', 0, 0, b'c'];
    let names = observed.as_slice();
    let first = next_attribute_name(names, 0);
    let final_name = next_attribute_name(names, 3);
    let exhausted = next_attribute_name(names, 6);
    proof { assert(observed@ =~= seq![0u8, b'a', b'b', 0u8, 0u8, b'c']); }
    assert(first == Some((1usize, 3usize)));
    assert(final_name == Some((5usize, 6usize)));
    assert(exhausted is None);
}

}
