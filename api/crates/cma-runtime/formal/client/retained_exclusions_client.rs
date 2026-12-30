use cma_runtime::retained_exclusions::{archive_exclusion_bytes, archive_exclusion_sequence, checked_archive_output, archive_path_precedes,
    archive_paths_contain, archive_shared_prefix, archive_first_difference, archive_difference_decides, ArchiveExclusion, exclusion_bytes, retained_expansion_plan, retained_slot_plan};
use vstd::prelude::*;

verus! {

pub fn check_retained_slots(missing: &[u8])
    requires missing@.len() == 0,
{
    let empty: [&[u8]; 0] = [];
    let invalid: [&[u8]; 1] = [missing];
    proof! {
        assert(empty@.len() == 0);
        assert(invalid@.len() == 1 && invalid@[0] == missing);
        assert(!cma_runtime::decisions::retained_alias_slot(invalid@[0], true));
    }
    let defaults = retained_slot_plan(&empty);
    let refused = retained_slot_plan(&invalid);
    assert((defaults matches Some(rows) && rows@.len() == 1 && exclusion_bytes(rows@[0]) == b".codex/tmp/arg0"@) && refused is None); // checks retained_slot_plan_rule as retained-slot-plan with retained_exclusions_client::check_retained_slots in retained_slot_plan_contract
}

pub fn check_retained_expansion() {
    let paths: [&[u8]; 1] = [b".codex/tmp/arg0"];
    let expanded = retained_expansion_plan(&paths);
    proof! {
        assert(paths@.len() == 1 && paths@[0]@ =~= b".codex/tmp/arg0"@);
        assert(cma_runtime::enforcement::retained_helper_rule(paths@[0]@, true));
        reveal_with_fuel(cma_runtime::retained_exclusions::expanded_rows, 2);
    }
    assert(expanded@.len() == 2 && exclusion_bytes(expanded@[0]) == b".codex/tmp/arg0"@ && exclusion_bytes(expanded@[1]) == b".codex/tmp/arg0"@ + b"-linux"@); // checks retained_expansion_plan_rule as retained-expansion-plan with retained_exclusions_client::check_retained_expansion in retained_expansion_plan_contract
    let unrelated: [&[u8]; 1] = [b"project/tmp/arg0"];
    let original = retained_expansion_plan(&unrelated);
    proof! { reveal_with_fuel(cma_runtime::retained_exclusions::expanded_rows, 2); }
    assert(original@.len() == 1 && exclusion_bytes(original@[0]) == b"project/tmp/arg0"@);
}

pub fn check_archive_exclusion_bytes(path: ArchiveExclusion<'_>) {
    let encoded = archive_exclusion_bytes(path);
    assert(encoded@ == path.0@ + path.1@ + path.2@); // checks archive_exclusion_bytes_rule as archive-exclusion-bytes with retained_exclusions_client::check_archive_exclusion_bytes in archive_exclusion_bytes_contract
}

pub fn check_archive_exclusion_sequence(entries: &[ArchiveExclusion<'_>]) {
    let encoded = archive_exclusion_sequence(entries);
    assert(encoded@.len() == entries@.len()); // checks archive_exclusion_sequence_rule as archive-exclusion-sequence with retained_exclusions_client::check_archive_exclusion_sequence in archive_exclusion_sequence_contract
    assert(forall |i: int| 0 <= i < entries@.len() ==> (#[trigger] encoded@[i])@
        == entries@[i].0@ + entries@[i].1@ + entries@[i].2@);
    let empty: [ArchiveExclusion<'_>; 0] = [];
    let absent = archive_exclusion_sequence(&empty);
    assert(absent@.len() == 0);
}

pub fn check_archive_path_order() {
    let prefix_literal = [b'a'];
    let longer_literal = [b'a', b'a'];
    let later_literal = [b'a', b'z'];
    let prefix = prefix_literal.as_slice();
    let longer = longer_literal.as_slice();
    let later = later_literal.as_slice();
    proof! {
        assert(prefix@ =~= seq![97u8]);
        assert(longer@ =~= seq![97u8, 97u8]);
        assert(later@ =~= seq![97u8, 122u8]);
        assert(prefix@[0] == b'a' && longer@[0] == b'a' && later@[0] == b'a');
        assert(longer@[1] == b'a' && later@[1] == b'z');
        assert forall |i: int| 0 <= i < 1 implies #[trigger] prefix@[i] == longer@[i] by {
            assert(i == 0);
        }
        assert(archive_shared_prefix(prefix@, longer@, 1));
        assert forall |i: int| 0 <= i < 1 implies #[trigger] longer@[i] == later@[i] by {
            assert(i == 0);
        }
        assert forall |i: int| 0 <= i < 1 implies #[trigger] later@[i] == longer@[i] by {
            assert(i == 0);
        }
        assert(archive_first_difference(longer@, later@, 1));
        assert(archive_first_difference(later@, longer@, 1));
        archive_difference_decides(longer@, later@, 1);
        archive_difference_decides(later@, longer@, 1);
    }
    let proper_prefix = archive_path_precedes(prefix, longer);
    assert(proper_prefix); // checks archive_path_precedes_rule as archive-path-precedes with retained_exclusions_client::check_archive_path_order in archive_path_order_contract
    let ascending = archive_path_precedes(longer, later);
    let descending = archive_path_precedes(later, longer);
    let equal = archive_path_precedes(longer, longer);
    assert(ascending && !descending && !equal);
}

pub fn check_archive_output(input: &[Vec<u8>], output: Vec<Vec<u8>>, positions: &[usize]) {
    let accepted = checked_archive_output(input, output, positions);
    assert(accepted matches Some(ordered) ==> (forall |path: Seq<u8>| #[trigger] archive_paths_contain(input@, path) <==> #[trigger] archive_paths_contain(ordered@, path))); // checks archive_output_rule as archive-output with retained_exclusions_client::check_archive_output in archive_output_contract
    let empty_paths: [Vec<u8>; 0] = [];
    let empty_positions: [usize; 0] = [];
    let stray_position: [usize; 1] = [0];
    let empty = checked_archive_output(&empty_paths, Vec::new(), &empty_positions);
    let wrong = checked_archive_output(&empty_paths, Vec::new(), &stray_position);
    assert(empty is Some && wrong is None);
}

}
