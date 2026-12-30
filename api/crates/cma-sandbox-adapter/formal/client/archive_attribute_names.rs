use cma_sandbox_adapter::archive_source::attributes_policy::next_attribute_name;
use vstd::prelude::*;

verus! {

pub fn check_archive_attribute_name(names: &[u8], from: usize) {
    let result = next_attribute_name(names, from);
    let ghost valid = match result {
        Some((start, end)) => from <= start < end <= names@.len()
            && (!exists |i: int| from <= i < start && #[trigger] names@[i] != 0)
            && (!exists |i: int| start <= i < end && #[trigger] names@[i] == 0)
            && (end == names@.len() || names@[end as int] == 0),
        None => !exists |i: int| from <= i < names@.len() && #[trigger] names@[i] != 0,
    };
    assert(valid); // checks archive_attribute_name_rule with check_archive_attribute_name in archive_attribute_names_preserve_list_order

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
