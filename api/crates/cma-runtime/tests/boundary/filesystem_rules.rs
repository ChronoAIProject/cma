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
fn descriptor_version_rejects_changed_bytes_and_extensions() {
    assert!(descriptor_file_version_matches(b"abc", b"abc"));
    assert!(!descriptor_file_version_matches(b"abd", b"abc"));
    assert!(!descriptor_file_version_matches(b"abcd", b"abc"));
}
