use cma_runtime::filesystem_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_exact_path_part(left: PathPart<'_>, right: PathPart<'_>) {
    let matched = same_path_part(left, right);
    assert(matched && left is Normal ==> right is Normal); // checks exact_path_part_rule with filesystem_rules_client::check_exact_path_part in filesystem_rules::filesystem_components_keep_native_kind_and_bytes
    let root = same_path_part(PathPart::Root, PathPart::Root);
    let wrong = same_path_part(PathPart::Root, PathPart::Current);
    assert(root && !wrong);
}

pub fn check_path_component_window(left: &[PathPart<'_>], right: &[PathPart<'_>], count: usize) {
    let matched = path_components_equal(left, 0, right, 0, count);
    assert(matched ==> count <= left@.len()); // checks path_component_window_rule with filesystem_rules_client::check_path_component_window in filesystem_rules::filesystem_component_windows_keep_prefix_direction
    let empty = path_components_equal(&[], 0, &[], 0, 0);
    let beyond = path_components_equal(&[], 0, &[], 0, 1);
    assert(empty && !beyond);
}

pub fn check_runtime_root_coverage(
    home: &[PathPart<'_>], root: &[PathPart<'_>], requested: &[PathPart<'_>], removing: bool,
) {
    let private = covers_protected_runtime_root(home, root, requested, removing);
    assert(private ==> root@.len() >= home@.len() - 1); // checks runtime_root_coverage_rule with filesystem_rules_client::check_runtime_root_coverage in filesystem_rules::filesystem_root_exception_protects_descendants_and_removal_ancestors
    let protected = covers_protected_runtime_root(&[], &[], &[], false);
    let outside = covers_protected_runtime_root(&[PathPart::Root], &[], &[], true);
    assert(protected && !outside);
}

pub fn check_runtime_state_coverage(
    home: &[PathPart<'_>], state: &[PathPart<'_>], checkpoint: &[PathPart<'_>],
    request: &[PathPart<'_>], removing: bool,
) {
    let private = covers_private_runtime_paths(home, state, checkpoint, request, removing);
    let state_covered = covers_protected_runtime_root(home, state, request, removing);
    let checkpoint_covered = covers_protected_runtime_root(home, checkpoint, request, removing);
    assert(private ==> state_covered || checkpoint_covered); // checks runtime_state_coverage_rule with filesystem_rules_client::check_runtime_state_coverage in filesystem_rules::runtime_filesystem_scope_covers_state_and_checkpoint_independently
    assert(state_covered || checkpoint_covered ==> private);
    let protected = covers_private_runtime_paths(&[], &[], &[], &[], false);
    let outside = covers_private_runtime_paths(&[PathPart::Root], &[], &[], &[], true);
    assert(protected && !outside);
}

pub fn check_observed_relative_path(original: &str, converted: Option<&str>, parts: &[PathPart<'_>]) {
    let allowed = observed_relative_path_allowed(original, converted, parts);
    assert(allowed ==> (forall|i: int| 0 <= i < parts@.len() ==> (#[trigger] parts@[i]) is Normal)); // checks observed_relative_path_rule with filesystem_rules_client::check_observed_relative_path in filesystem_rules::relative_filesystem_path_requires_only_normal_components_and_exact_text
    assert(allowed ==> converted is Some && converted->Some_0@ == original@);
    let missing = observed_relative_path_allowed("good", None, &[]);
    assert(!missing);
}

pub fn check_descriptor_removal_plan(mode: u32, mask: u32, directory: u32, recursive: bool, depth: usize) {
    let plan = plan_descriptor_removal(mode, mask, directory, recursive, depth);
    assert(plan is Descend ==> recursive);
    if let RemovalKind::Descend(next) = plan {
        assert(next as int == depth as int + 1); // checks descriptor_removal_plan_rule with filesystem_rules_client::check_descriptor_removal_plan in filesystem_rules::descriptor_removal_distinguishes_files_recursion_and_depth
    }
    assert(0u32 & 1u32 == 0u32) by (bit_vector);
    assert(1u32 & 1u32 == 1u32) by (bit_vector);
    let leaf = plan_descriptor_removal(0, 1, 1, true, 64);
    let empty_dir = plan_descriptor_removal(1, 1, 1, false, 64);
    let descend = plan_descriptor_removal(1, 1, 1, true, 64);
    let exhausted = plan_descriptor_removal(1, 1, 1, true, usize::MAX);
    assert(leaf is Leaf);
    assert(empty_dir is Directory);
    assert(exhausted is Exhausted);
    assert(descend matches RemovalKind::Descend(next) && next == 65);
}

pub fn check_descriptor_identity(device: u64, inode: u64, current_device: u64, current_inode: u64) {
    let same = descriptor_identity_matches(device, inode, current_device, current_inode);
    assert(same ==> inode == current_inode); // checks descriptor_device_inode_rule with filesystem_rules_client::check_descriptor_identity in filesystem_rules::descriptor_unlink_refuses_both_device_and_inode_changes
    assert(same ==> device == current_device);
    let exact = descriptor_identity_matches(1, 2, 1, 2);
    let swapped = descriptor_identity_matches(1, 2, 1, 3);
    assert(exact && !swapped);
}

pub fn check_descriptor_file_version(observed: &[u8], retained: &[u8]) {
    let matched = descriptor_file_version_matches(observed, retained);
    assert(matched ==> observed@.len() == retained@.len()); // checks descriptor_file_version_rule with filesystem_rules_client::check_descriptor_file_version in filesystem_rules::descriptor_version_rejects_changed_bytes_and_extensions
    assert(matched && observed@.len() > 0 ==> observed@[0] == retained@[0]);
    assert(observed@ == retained@ ==> matched);
    let first: &[u8] = &[b'a'];
    let other: &[u8] = &[b'b'];
    assert(first@ =~= seq![b'a']);
    assert(other@ =~= seq![b'b']);
    assert(first@[0] != other@[0]);
    let same = descriptor_file_version_matches(first, first);
    let extended = descriptor_file_version_matches(first, &[]);
    let different = descriptor_file_version_matches(first, other);
    assert(same && !extended && !different);
}

}
