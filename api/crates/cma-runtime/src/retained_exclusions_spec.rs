use crate::decisions::retained_alias_slot;
use crate::enforcement::{matches_at, retained_helper_rule, same_bytes};

verus! {

pub open spec fn exclusion_bytes(path: ArchiveExclusion<'_>) -> Seq<u8> {
    path.0@ + path.1@ + path.2@
}

pub open spec fn retained_slot_rows(
    slots: Seq<&[u8]>, count: int, rows: Seq<ArchiveExclusion<'_>>,
) -> bool {
    &&& rows.len() == count + 1
    &&& exclusion_bytes(rows[0]) == b".codex/tmp/arg0"@
    &&& forall |i: int| 0 <= i < count ==> retained_alias_slot(#[trigger] slots[i], true)
    &&& forall |i: int| 0 <= i < count ==>
        exclusion_bytes(#[trigger] rows[i + 1]) == b".cma/agents/"@ + slots[i]@ + b"/home/tmp/arg0"@
}

pub open spec fn retained_slot_plan_rule(slots: &[&[u8]], result: Option<Vec<ArchiveExclusion<'_>>>) -> bool {
    &&& result is Some <==> (forall |i: int| 0 <= i < slots@.len() ==> retained_alias_slot(#[trigger] slots@[i], true))
    &&& result matches Some(rows) ==> retained_slot_rows(slots@, slots@.len() as int, rows@)
}

pub open spec fn expanded_rows(paths: Seq<&[u8]>, rows: Seq<ArchiveExclusion<'_>>) -> bool
    decreases paths.len()
{
    if paths.len() == 0 {
        rows.len() == 0
    } else {
        let path = paths.last();
        let alias = retained_helper_rule(path@, true);
        let count = if alias { 2int } else { 1int };
        &&& rows.len() >= count
        &&& exclusion_bytes(rows[rows.len() - count]) == path@
        &&& alias ==> exclusion_bytes(rows.last()) == path@ + b"-linux"@
        &&& expanded_rows(paths.drop_last(), rows.take(rows.len() - count))
    }
}

pub open spec fn retained_expansion_plan_rule(paths: &[&[u8]], result: Vec<ArchiveExclusion<'_>>) -> bool {
    expanded_rows(paths@, result@)
}

pub open spec fn archive_exclusion_bytes_rule(path: ArchiveExclusion<'_>, result: Vec<u8>) -> bool {
    result@ == exclusion_bytes(path)
}


pub open spec fn archive_exclusion_sequence_rule(
    entries: &[ArchiveExclusion<'_>], output: Vec<Vec<u8>>,
) -> bool {
    &&& output@.len() == entries@.len()
    &&& forall |i: int| 0 <= i < entries@.len()
        ==> (#[trigger] output@[i])@ == exclusion_bytes(entries@[i])
}

pub open spec fn archive_shared_prefix(left: Seq<u8>, right: Seq<u8>, end: int) -> bool {
    forall |i: int| 0 <= i < end ==> #[trigger] left[i] == right[i]
}

pub open spec fn archive_first_difference(left: Seq<u8>, right: Seq<u8>, i: int) -> bool {
    &&& 0 <= i < left.len() && i < right.len()
    &&& archive_shared_prefix(left, right, i)
    &&& left[i] != right[i]
}

pub open spec fn archive_byte_less(left: Seq<u8>, right: Seq<u8>) -> bool {
    ||| left.len() < right.len() && archive_shared_prefix(left, right, left.len() as int)
    ||| exists |i: int| #[trigger] archive_first_difference(left, right, i) && left[i] < right[i]
}

pub open spec fn archive_path_precedes_rule(left: &[u8], right: &[u8], result: bool) -> bool {
    result == archive_byte_less(left@, right@)
}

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

pub open spec fn archive_paths_ascending(paths: Seq<Vec<u8>>, i: int) -> bool {
    archive_byte_less(paths[i - 1]@, paths[i]@)
}

pub open spec fn archive_position_matches(
    input: Seq<Vec<u8>>, output: Seq<Vec<u8>>, positions: Seq<usize>, i: int,
) -> bool {
    let position = positions[i] as int;
    0 <= position < output.len() && input[i]@ == output[position]@
}

pub open spec fn archive_position_visited(positions: Seq<usize>, count: int, index: int) -> bool {
    exists |visit: int| 0 <= visit < count && (#[trigger] positions[visit]) as int == index
}

pub open spec fn archive_output_witness(
    input: Seq<Vec<u8>>, output: Seq<Vec<u8>>, positions: Seq<usize>,
) -> bool {
    &&& positions.len() == input.len()
    &&& forall |i: int| 1 <= i < output.len() ==> #[trigger] archive_paths_ascending(output, i)
    &&& forall |i: int| 0 <= i < input.len() ==> #[trigger] archive_position_matches(input, output, positions, i)
    &&& forall |i: int| 0 <= i < output.len() ==> #[trigger] archive_position_visited(positions, input.len() as int, i)
}

pub open spec fn archive_paths_contain(paths: Seq<Vec<u8>>, path: Seq<u8>) -> bool {
    exists |i: int| 0 <= i < paths.len() && (#[trigger] paths[i])@ == path
}

pub open spec fn archive_same_paths(input: Seq<Vec<u8>>, output: Seq<Vec<u8>>) -> bool {
    forall |path: Seq<u8>| #[trigger] archive_paths_contain(input, path)
        <==> #[trigger] archive_paths_contain(output, path)
}

pub open spec fn archive_output_rule(
    input: &[Vec<u8>], output: Vec<Vec<u8>>, positions: &[usize], result: Option<Vec<Vec<u8>>>,
) -> bool {
    &&& (result is Some) == archive_output_witness(input@, output@, positions@)
    &&& result matches Some(ordered) ==> ordered@ == output@ && archive_same_paths(input@, ordered@)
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
