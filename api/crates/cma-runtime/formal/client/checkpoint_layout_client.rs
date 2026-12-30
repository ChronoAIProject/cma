use cma_runtime::checkpoint_layout::*;
use cma_runtime::enforcement::PayloadRefusal;
use vstd::prelude::*;

verus! {

pub fn check_checkpoint_file_offsets(files: &[Option<u64>], limit: u64) {
    let result = checkpoint_file_offsets(files, limit);
    if let Ok(offsets) = result {
        assert(forall|i: int| 0 <= i < files@.len() && files@[i] is None ==> (#[trigger] offsets@[i]) is None); // checks checkpoint_layout_rule with checkpoint_layout_client::check_checkpoint_file_offsets in checkpoint_layout::checkpoint_offsets_use_only_file_sizes_and_every_prefix
        assert(offsets@.len() == files@.len());
    }
    let empty = checkpoint_file_offsets(&[], 0);
    assert(empty is Ok && empty->Ok_0@.len() == 0);
}

pub fn check_checkpoint_name_order(left: &[u8], right: &[u8]) {
    let ordered = checkpoint_name_ordered(left, right);
    let ghost common = if left@.len() < right@.len() { left@.len() } else { right@.len() };
    assert(ordered && (forall|i: int| 0 <= i < common ==> #[trigger] left@[i] == right@[i]) ==> left@.len() <= right@.len()); // checks checkpoint_name_order_rule with checkpoint_layout_client::check_checkpoint_name_order in checkpoint_layout::checkpoint_names_follow_lexicographic_order
    let equal = checkpoint_name_ordered(&[], &[]);
    let inverted = checkpoint_name_ordered(&[1u8], &[]);
    assert(equal && !inverted);
}

pub fn check_checkpoint_path_order(paths: &[&[u8]]) {
    let ordered = checkpoint_paths_ordered(paths);
    if paths.len() >= 2 {
        let first_pair = checkpoint_name_ordered(paths[0], paths[1]);
        assert(ordered ==> first_pair); // checks checkpoint_paths_order_rule with checkpoint_layout_client::check_checkpoint_path_order in checkpoint_layout::checkpoint_paths_keep_the_sorted_sequence
    }
    let empty = checkpoint_paths_ordered(&[]);
    assert(empty);
}

pub fn check_checkpoint_manifest_offsets(entries: &[CheckpointLayoutEntry<'_>]) {
    let offsets = checkpoint_manifest_offsets(entries);
    if let Ok(offsets) = offsets {
        assert(forall|i: int| 0 <= i < entries@.len() && !(entries@[i].kind is File) ==> (#[trigger] offsets@[i]) is None); // checks checkpoint_manifest_offsets_rule with checkpoint_layout_client::check_checkpoint_manifest_offsets in checkpoint_layout::checkpoint_manifest_layout_uses_observed_kind_and_fixed_limit
    }
    let empty = checkpoint_manifest_offsets(&[]);
    assert(empty is Ok && empty->Ok_0@.len() == 0);
}

pub fn check_checkpoint_manifest_payload(offset: u64, length: u64) {
    let result = checkpoint_manifest_payload(offset, length);
    if let Ok(end) = result {
        assert(end <= 17_179_869_184u64); // checks checkpoint_manifest_payload_rule with checkpoint_layout_client::check_checkpoint_manifest_payload in checkpoint_layout::checkpoint_manifest_layout_uses_observed_kind_and_fixed_limit
    }
    let exact = checkpoint_manifest_payload(17_179_869_184u64, 0);
    let excess = checkpoint_manifest_payload(17_179_869_184u64, 1);
    assert(exact == Ok(17_179_869_184u64) && excess == Err(PayloadRefusal::Limit));
}

}
