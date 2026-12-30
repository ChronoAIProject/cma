use cma_sandbox_adapter::archive_source::attributes_policy::{
    attribute_slot_available, bounded_attribute_bytes, exact_attribute_read,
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
    assert(exact); // checks archive_attribute_bytes_rule with check_archive_attribute_bytes in archive_attribute_bounds_preserve_exact_observations
    let last = bounded_attribute_bytes(1_048_575, 1);
    let excessive = bounded_attribute_bytes(1_048_576, 1);
    let failed = bounded_attribute_bytes(0, -1);
    assert(last == Some((1, 1_048_576)) && excessive.is_none() && failed.is_none());
}

pub fn check_archive_attribute_count(count: usize) {
    let available = attribute_slot_available(count);
    assert(!available == (count >= 128)); // checks archive_attribute_count_rule with check_archive_attribute_count in archive_attribute_bounds_preserve_exact_observations
    let last = attribute_slot_available(127);
    let full = attribute_slot_available(128);
    assert(last && !full);
}

pub fn check_archive_attribute_read(expected: usize, actual: isize) {
    let exact = exact_attribute_read(expected, actual);
    assert(!exact == ((actual as int) < (expected as int) || (actual as int) > (expected as int))); // checks archive_attribute_read_rule with check_archive_attribute_read in archive_attribute_bounds_preserve_exact_observations
    let equal = exact_attribute_read(2, 2);
    let truncated = exact_attribute_read(2, 1);
    let failed = exact_attribute_read(0, -1);
    assert(equal && !truncated && !failed);
}

}
