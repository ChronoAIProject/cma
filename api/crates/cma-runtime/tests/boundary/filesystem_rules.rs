use cma_runtime::filesystem_rules::*;
use PathPart::{Normal, Root};

#[test]
fn filesystem_components_keep_native_kind_and_bytes() {
    assert!(same_path_part(Normal(b"home"), Normal(b"home")));
    assert!(!same_path_part(Normal(b"home"), Normal(b"homes")));
    assert!(!same_path_part(Normal(b"/"), Root));
    assert!(same_path_part(Normal(&[0xff]), Normal(&[0xff])));
}

#[test]
fn filesystem_component_windows_keep_prefix_direction() {
    let path = [Root, Normal(b"home"), Normal(b"cma")];
    assert!(path_components_equal(&path, 1, &[Normal(b"home")], 0, 1));
    assert!(!path_components_equal(&path, 0, &[Normal(b"home")], 0, 1));
    assert!(!path_components_equal(&path, 4, &[], 0, 0));
}

#[test]
fn filesystem_root_exception_protects_descendants_and_removal_ancestors() {
    let home = [Root, Normal(b"home"), Normal(b"cma")];
    let sibling = [Root, Normal(b"home"), Normal(b"state")];
    let child = [Normal(b"state"), Normal(b"nested")];
    assert!(covers_protected_runtime_root(&home, &sibling, &child, false));
    assert!(!covers_protected_runtime_root(&home, &sibling, &[], false));
    assert!(covers_protected_runtime_root(&home, &sibling, &[], true));
    assert!(!covers_protected_runtime_root(&home, &[Root, Normal(b"other")], &[], true));
    assert!(!covers_protected_runtime_root(&home[..2], &sibling, &[Normal(b"states")], true));
}

#[test]
fn runtime_filesystem_scope_covers_state_and_checkpoint_independently() {
    let home = [Root, Normal(b"home"), Normal(b"tenant")];
    let state = [Root, Normal(b"home"), Normal(b"tenant"), Normal(b"state")];
    let checkpoint = [Root, Normal(b"home"), Normal(b"tenant"), Normal(b"checkpoint")];
    assert!(covers_private_runtime_paths(&home, &state, &checkpoint, &[Normal(b"state")], false));
    assert!(covers_private_runtime_paths(&home, &state, &checkpoint, &[Normal(b"checkpoint")], false));
    assert!(!covers_private_runtime_paths(&home, &state, &checkpoint, &[Normal(b"public")], true));
}

#[test]
fn relative_filesystem_path_requires_only_normal_components_and_exact_text() {
    assert!(observed_relative_path_allowed("a/b", Some("a/b"), &[Normal(b"a"), Normal(b"b")]));
    assert!(!observed_relative_path_allowed("a/b", Some("a/b"), &[Root, Normal(b"a"), Normal(b"b")]));
    assert!(!observed_relative_path_allowed("../b", Some("../b"), &[PathPart::Parent, Normal(b"b")]));
    assert!(!observed_relative_path_allowed("a/b", Some("a/c"), &[Normal(b"a"), Normal(b"b")]));
    assert!(!observed_relative_path_allowed("a/b", None, &[Normal(b"a"), Normal(b"b")]));
}

#[test]
fn descriptor_removal_distinguishes_files_recursion_and_depth() {
    use RemovalKind::{Descend, Directory, Exhausted, Leaf};
    assert_eq!(plan_descriptor_removal(0o100600, 0o170000, 0o040000, true, 64), Leaf);
    assert_eq!(plan_descriptor_removal(0o040700, 0o170000, 0o040000, false, 64), Directory);
    assert_eq!(plan_descriptor_removal(0o040700, 0o170000, 0o040000, true, 64), Descend(65));
    assert_eq!(plan_descriptor_removal(0o040700, 0o170000, 0o040000, true, usize::MAX), Exhausted);
}

#[test]
fn descriptor_unlink_refuses_both_device_and_inode_changes() {
    assert!(descriptor_identity_matches(1, 2, 1, 2));
    assert!(!descriptor_identity_matches(1, 2, 1, 3));
    assert!(!descriptor_identity_matches(1, 2, 3, 2));
}

#[test]
fn descriptor_removal_starts_in_destructive_scope_at_depth_zero() {
    let shallow = descriptor_removal_start(false, 10_000);
    assert!(shallow.removing);
    assert!(!shallow.recursive);
    assert_eq!((shallow.remaining, shallow.depth), (10_000, 0));
    let recursive = descriptor_removal_start(true, 0);
    assert!(recursive.recursive);
    assert!(recursive.removing);
    assert_eq!((recursive.remaining, recursive.depth), (0, 0));
}

#[test]
fn descriptor_rename_source_requires_one_link_and_regular_kind() {
    assert!(descriptor_rename_source(0o100600, 1, 0o170000, 0o100000));
    assert!(!descriptor_rename_source(0o100600, 2, 0o170000, 0o100000));
    assert!(!descriptor_rename_source(0o100600, 0, 0o170000, 0o100000));
    assert!(!descriptor_rename_source(0o120600, 1, 0o170000, 0o100000));
}

#[test]
fn descriptor_open_retains_the_request_and_all_protections() {
    assert_eq!(descriptor_open_flags(1, 2, 4, 8), 15);
    assert_eq!(descriptor_open_flags(0, 2, 4, 8), 14);
    assert_eq!(descriptor_open_flags(8, 2, 4, 8), 14);
}

#[test]
fn descriptor_open_transfers_zero_and_rejects_negative() {
    assert_eq!(descriptor_open_result(-1), None);
    assert_eq!(descriptor_open_result(0), Some(0));
    assert_eq!(descriptor_open_result(i32::MAX), Some(i32::MAX));
}

#[test]
fn descriptor_effect_status_is_exactly_zero() {
    assert!(descriptor_effect_succeeded(0));
    assert!(!descriptor_effect_succeeded(1));
    assert!(!descriptor_effect_succeeded(-1));
    assert_eq!(descriptor_directory_read_error(0), None);
    assert_eq!(descriptor_directory_read_error(libc::EIO), Some(libc::EIO));
}

#[test]
fn descriptor_collision_requires_either_native_errno() {
    assert!(descriptor_rename_collision(Some(11), 11, 22));
    assert!(descriptor_rename_collision(Some(22), 11, 22));
    assert!(!descriptor_rename_collision(Some(33), 11, 22));
    assert!(!descriptor_rename_collision(None, 11, 22));
}

#[test]
fn descriptor_unlink_applies_the_directory_flag_only_to_directories() {
    assert_eq!(descriptor_unlink_flags(true, 512), 512);
    assert_eq!(descriptor_unlink_flags(false, 512), 0);
}

#[test]
fn descriptor_listing_excludes_only_dot_and_dot_dot() {
    assert!(!descriptor_entry_visible(b"."));
    assert!(!descriptor_entry_visible(b".."));
    assert!(descriptor_entry_visible(b".hidden"));
    assert!(descriptor_entry_visible(b"..."));
}

#[test]
fn descriptor_listing_includes_the_limit_and_refuses_the_next_child() {
    assert!(descriptor_listing_count_allowed(9_999, 10_000));
    assert!(descriptor_listing_count_allowed(10_000, 10_000));
    assert!(!descriptor_listing_count_allowed(10_001, 10_000));
}

#[test]
fn descriptor_component_rejects_reserved_and_nested_names() {
    assert!(descriptor_component_allowed(b"..."));
    assert!(descriptor_component_allowed("資料".as_bytes()));
    for invalid in [b"".as_slice(), b".", b"..", b"a/b", b"a\\b", b"a\0b"] {
        assert!(!descriptor_component_allowed(invalid));
    }
}
