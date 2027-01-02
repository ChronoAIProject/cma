//! Exact path entries covered by retained helper exclusions.

use crate::decisions::archive_slot;
use crate::enforcement::{exact_bytes, is_retained_helper_root};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_exclusions_spec.rs");

/// A path is the byte concatenation of these three segments.
pub type ArchiveExclusion<'a> = (&'a [u8], &'a [u8], &'a [u8]);

/// Each valid slot adds the exact historical helper path. A single invalid
/// slot refuses the whole capture plan, including any earlier entries.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_slot_plan_rule(slots, result)))]
pub fn retained_slot_plan<'a>(slots: &[&'a [u8]]) -> Option<Vec<ArchiveExclusion<'a>>> {
    let mut rows: Vec<ArchiveExclusion<'a>> = Vec::new();
    rows.push((b".codex/tmp/arg0", b"", b""));
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= slots@.len(),
            retained_slot_rows(slots@, index as int, rows@),
        decreases slots@.len() - index,
    ))]
    while index < slots.len() {
        let slot = slots[index];
        if !archive_slot(slot) {
            return None;
        }
        rows.push((b".cma/agents/", slot, b"/home/tmp/arg0"));
        index += 1;
    }
    Some(rows)
}

/// Keep each input verbatim. Add one Linux sibling for each recognized legacy
/// helper root. The set realization discards duplicate paths.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_expansion_plan_rule(paths, result)))]
pub fn retained_expansion_plan<'a>(paths: &[&'a [u8]]) -> Vec<ArchiveExclusion<'a>> {
    let mut rows: Vec<ArchiveExclusion<'a>> = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= paths@.len(),
            expanded_rows(paths@.take(index as int), rows@),
        decreases paths@.len() - index,
    ))]
    while index < paths.len() {
        let path = paths[index];
        #[cfg(verus_keep_ghost)]
        proof_decl! { let ghost prefix = rows@; }
        rows.push((path, b"", b""));
        let alias = is_retained_helper_root(path);
        if alias {
            rows.push((path, b"-linux", b""));
        }
        #[cfg(verus_keep_ghost)]
        proof! {
            let next = paths@.take(index as int + 1);
            assert(next.drop_last() =~= paths@.take(index as int));
            assert(next.last() == path);
            let additions = if alias { 2int } else { 1int };
            assert(rows@.len() == prefix.len() + additions);
            assert(rows@.take(prefix.len() as int) =~= prefix);
            assert(exclusion_bytes(rows@[prefix.len() as int]) == path@);
            if alias {
                assert(exclusion_bytes(rows@.last()) == path@ + b"-linux"@);
            }
            reveal_with_fuel(expanded_rows, 2);
            assert(expanded_rows(next, rows@));
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(paths@.take(index as int) =~= paths@);
        assert(expanded_rows(paths@, rows@));
    }
    rows
}

/// Assemble the proved path segments before converting to a native archive name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_exclusion_bytes_rule(path, result)))]
pub fn archive_exclusion_bytes(path: ArchiveExclusion<'_>) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(path.0);
    #[cfg(verus_keep_ghost)]
    proof! { assert(bytes@ =~= path.0@); }
    bytes.extend_from_slice(path.1);
    #[cfg(verus_keep_ghost)]
    proof! { assert(bytes@ =~= path.0@ + path.1@); }
    bytes.extend_from_slice(path.2);
    #[cfg(verus_keep_ghost)]
    proof! { assert(bytes@ =~= path.0@ + path.1@ + path.2@); }
    bytes
}

/// Render every planned exclusion in input order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_exclusion_sequence_rule(entries, result)))]
pub fn archive_exclusion_sequence(entries: &[ArchiveExclusion<'_>]) -> Vec<Vec<u8>> {
    let mut paths = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= entries@.len(),
            paths@.len() == index,
            forall |i: int| 0 <= i < index ==> (#[trigger] paths@[i])@ == exclusion_bytes(entries@[i]),
        decreases entries@.len() - index,
    ))]
    while index < entries.len() {
        paths.push(archive_exclusion_bytes(entries[index]));
        index += 1;
    }
    paths
}

/// Compare two byte paths by the first differing byte or by proper prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_path_precedes_rule(left, right, result)))]
pub fn archive_path_precedes(left: &[u8], right: &[u8]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= left@.len(), index <= right@.len(),
            archive_shared_prefix(left@, right@, index as int),
        decreases left@.len() - index,
    ))]
    while index < left.len() && index < right.len() {
        if left[index] != right[index] {
            let earlier = left[index] < right[index];
            #[cfg(verus_keep_ghost)]
            proof! {
                archive_difference_decides(left@, right@, index as int);
            }
            return earlier;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(forall |i: int| 0 <= i < left@.len() && i < right@.len()
            ==> !archive_first_difference(left@, right@, i));
    }
    left.len() < right.len()
}

/// Check that native sorting and deduplication realized the planned path set.
/// `positions` maps each input path to its matching index in the output.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_output_rule(input, output, positions, result)))]
pub fn checked_archive_output(
    input: &[Vec<u8>],
    output: Vec<Vec<u8>>,
    positions: &[usize],
) -> Option<Vec<Vec<u8>>> {
    if positions.len() != input.len() {
        return None;
    }
    let mut seen = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= output@.len(), seen@.len() == index,
            forall |i: int| 0 <= i < index ==> !(#[trigger] seen@[i]),
            forall |i: int| 1 <= i < index ==> #[trigger] archive_paths_ascending(output@, i),
        decreases output@.len() - index,
    ))]
    while index < output.len() {
        if index > 0 {
            let ascending = archive_path_precedes(&output[index - 1], &output[index]);
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(ascending == archive_paths_ascending(output@, index as int));
            }
            if !ascending {
                return None;
            }
        }
        seen.push(false);
        index += 1;
    }

    let mut input_index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant input_index <= input@.len(),
            positions@.len() == input@.len(),
            seen@.len() == output@.len(),
            forall |i: int| 1 <= i < output@.len() ==> #[trigger] archive_paths_ascending(output@, i),
            forall |i: int| 0 <= i < input_index ==> #[trigger] archive_position_matches(input@, output@, positions@, i),
            forall |i: int| 0 <= i < seen@.len() ==> (#[trigger] seen@[i])
                == archive_position_visited(positions@, input_index as int, i),
        decreases input@.len() - input_index,
    ))]
    while input_index < input.len() {
        let position = positions[input_index];
        if position >= output.len() {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(!archive_position_matches(input@, output@, positions@, input_index as int));
            }
            return None;
        }
        let equal = exact_bytes(&input[input_index], &output[position]);
        #[cfg(verus_keep_ghost)]
        proof! {
            let expected = input@[input_index as int]@;
            let observed = output@[position as int]@;
            assert(equal == crate::enforcement::same_bytes(expected, observed));
            archive_byte_equality(expected, observed);
            assert(equal == archive_position_matches(input@, output@, positions@, input_index as int));
        }
        if !equal {
            return None;
        }
        #[cfg(verus_keep_ghost)]
        proof_decl! { let ghost prior = seen@; }
        seen[position] = true;
        #[cfg(verus_keep_ghost)]
        proof! {
            assert forall |i: int| 0 <= i < seen@.len() implies (#[trigger] seen@[i])
                == archive_position_visited(positions@, input_index as int + 1, i) by {
                if i == position {
                    assert(positions@[input_index as int] as int == i);
                } else {
                    assert(seen@[i] == prior[i]);
                    if archive_position_visited(positions@, input_index as int + 1, i) {
                        let visit = choose |visit: int| 0 <= visit < input_index + 1
                            && positions@[visit] as int == i;
                        assert(visit < input_index);
                    }
                }
            }
        }
        input_index += 1;
    }

    let mut output_index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant output_index <= output@.len(),
            positions@.len() == input@.len(),
            seen@.len() == output@.len(),
            forall |i: int| 1 <= i < output@.len() ==> #[trigger] archive_paths_ascending(output@, i),
            forall |i: int| 0 <= i < input@.len() ==> #[trigger] archive_position_matches(input@, output@, positions@, i),
            forall |i: int| 0 <= i < seen@.len() ==> (#[trigger] seen@[i])
                == archive_position_visited(positions@, input@.len() as int, i),
            forall |i: int| 0 <= i < output_index ==> #[trigger] seen@[i],
        decreases output@.len() - output_index,
    ))]
    while output_index < output.len() {
        if !seen[output_index] {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(!archive_position_visited(positions@, input@.len() as int, output_index as int));
            }
            return None;
        }
        output_index += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        assert forall |i: int| 0 <= i < output@.len() implies
            #[trigger] archive_position_visited(positions@, input@.len() as int, i) by {
            assert(seen@[i]);
        }
        archive_output_membership(input@, output@, positions@);
    }
    Some(output)
}

#[cfg(verus_keep_ghost)]
verus! {

pub proof fn archive_difference_decides(left: Seq<u8>, right: Seq<u8>, index: int)
    requires archive_first_difference(left, right, index),
    ensures archive_byte_less(left, right) == (left[index] < right[index]),
{
    if left[index] < right[index] {
        assert(archive_first_difference(left, right, index));
    } else {
        assert(!archive_shared_prefix(left, right, left.len() as int));
        assert forall |i: int| #[trigger] archive_first_difference(left, right, i)
            implies !(left[i] < right[i]) by {
            if i < index {
                assert(left[i] == right[i]);
            } else if index < i {
                assert(left[index] == right[index]);
            }
        }
    }
}

proof fn archive_byte_equality(left: Seq<u8>, right: Seq<u8>)
    ensures same_bytes(left, right) == (left == right),
{
    if same_bytes(left, right) {
        assert(matches_at(left, right, 0));
        assert(left.len() == right.len());
        assert forall |i: int| 0 <= i < left.len() implies #[trigger] left[i] == right[i] by {
            assert(left[0 + i] == right[i]);
        }
        assert(left =~= right);
    } else if left == right {
        assert(matches_at(left, right, 0));
        assert(same_bytes(left, right));
    }
}

proof fn archive_output_membership(
    input: Seq<Vec<u8>>, output: Seq<Vec<u8>>, positions: Seq<usize>,
)
    requires archive_output_witness(input, output, positions),
    ensures archive_same_paths(input, output),
{
    assert forall |path: Seq<u8>| #[trigger] archive_paths_contain(input, path)
        <==> #[trigger] archive_paths_contain(output, path) by {
        if archive_paths_contain(input, path) {
            let i = choose |i: int| 0 <= i < input.len() && (#[trigger] input[i])@ == path;
            assert(archive_position_matches(input, output, positions, i));
            assert(output[positions[i] as int]@ == path);
        }
        if archive_paths_contain(output, path) {
            let i = choose |i: int| 0 <= i < output.len() && (#[trigger] output[i])@ == path;
            assert(archive_position_visited(positions, input.len() as int, i));
            let visit = choose |visit: int| 0 <= visit < input.len() && (#[trigger] positions[visit]) as int == i;
            assert(archive_position_matches(input, output, positions, visit));
            assert(input[visit]@ == path);
        }
    }
}

}
