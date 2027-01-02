use core::cmp::Ordering;

use cma_sandbox_ops::tombstone_rules::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
proof fn first_unequal_byte(left: Seq<u8>, right: Seq<u8>, position: int)
    requires directory_difference(left, right, position),
    ensures directory_less(left, right), !directory_less(right, left),
{
    if directory_less(right, left) {
        let other = choose |i: int| directory_difference(right, left, i);
        if other < position {
            assert(directory_symbol(left, other) == directory_symbol(right, other));
        } else if other > position {
            assert(directory_symbol(left, position) == directory_symbol(right, position));
        }
    }
}

pub fn check_directory_byte_order(short: &[u8], long: &[u8], first: &[u8], second: &[u8])
    requires
        short@.len() == 2, long@.len() == 3,
        short@[0] == long@[0], short@[1] == long@[1],
        first@.len() == 3, second@.len() == 3,
        first@[0] == second@[0], first@[1] < second@[1],
{
    let prefix = compare_directory_bytes(short, long);
    let reverse = compare_directory_bytes(long, short);
    let difference = compare_directory_bytes(first, second);
    let same = compare_directory_bytes(short, short);
    proof! {
        assert(directory_difference(short@, long@, 2));
        assert(directory_difference(first@, second@, 1));
        first_unequal_byte(short@, long@, 2);
        first_unequal_byte(first@, second@, 1);
    }
    assert(prefix == Ordering::Less && reverse == Ordering::Greater && difference == Ordering::Less && same == Ordering::Equal); // checks directory_byte_order_rule with tombstone_client::check_directory_byte_order in worker::lifecycle::tombstones::tests::directory_order_uses_the_full_bytes_and_proper_prefixes
}

pub fn check_normalize_tombstones(
    home: &str, first: Tombstone, second: Tombstone, later: Tombstone,
    foreign: Tombstone, empty_path: Tombstone,
)
    requires
        admitted_tombstone(home, first),
        admitted_tombstone(home, second),
        admitted_tombstone(home, later),
        first.1.spec_bytes() == second.1.spec_bytes(),
        first.2.spec_bytes() != second.2.spec_bytes(),
        later.1.spec_bytes() != first.1.spec_bytes(),
        tombstone_before(first, second), tombstone_before(second, later),
        foreign.0@ != home@,
        empty_path.0@ == home@, empty_path.1.spec_bytes().len() == 0,
{
    let mut rows = Vec::new();
    rows.push(later);
    rows.push(second);
    rows.push(first);
    rows.push(first);
    proof! {
        assert(rows@ =~= seq![later, second, first, first]);
        assert forall |i: int| 0 <= i < rows@.len() implies
            admitted_tombstone(home, #[trigger] rows@[i]) by {};
    }
    let ghost original = rows@;
    let result = normalize_tombstones(home, rows);
    let mut wrong_home = Vec::new();
    wrong_home.push(foreign);
    proof! { assert(!admitted_tombstone(home, wrong_home@[0])); }
    let rejected_home = normalize_tombstones(home, wrong_home);
    let mut missing_path = Vec::new();
    missing_path.push(empty_path);
    proof! { assert(!admitted_tombstone(home, missing_path@[0])); }
    let rejected_path = normalize_tombstones(home, missing_path);
    let empty = normalize_tombstones(home, Vec::new());
    proof! {
        if let Some(kept) = &result {
            assert(preserves_directory(kept@, original[2]));
            assert(preserves_directory(kept@, first));
            assert(preserves_directory(kept@, original[1]));
            assert(preserves_directory(kept@, second));
            assert(preserves_directory(kept@, original[0]));
            assert(preserves_directory(kept@, later));
        }
    }
    let ghost preserves_all = (&result) matches Some(kept) &&
        preserves_directory(kept@, first) &&
        preserves_directory(kept@, second) &&
        preserves_directory(kept@, later);
    assert(preserves_all && rejected_home is None && rejected_path is None && empty is Some); // checks normalize_tombstones_rule with tombstone_client::check_normalize_tombstones in worker::lifecycle::tombstones::tests::normalization_preserves_each_incarnation_and_refuses_foreign_authority
}
}
