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

#[test]
fn descriptor_home_admits_only_the_retained_path_in_production() {
    let retained = [Root, Normal(b"home"), Normal(b"cma")];
    let wrong = [Root, Normal(b"home"), Normal(b"other")];
    let child = [Root, Normal(b"home"), Normal(b"cma"), Normal(b"child")];
    assert!(matches!(descriptor_home(&retained, false), DescriptorHome::Persistent));
    assert!(matches!(descriptor_home(&retained, true), DescriptorHome::Persistent));
    assert!(matches!(descriptor_home(&wrong, false), DescriptorHome::Refused));
    assert!(matches!(descriptor_home(&child, false), DescriptorHome::Refused));
    assert!(matches!(descriptor_home(&wrong, true), DescriptorHome::Fixture));
}

#[test]
fn descriptor_descent_keeps_the_original_creation_intent() {
    assert_eq!(descriptor_descent(b"", true), None);
    assert_eq!(descriptor_descent(b"child", true), Some(true));
    assert_eq!(descriptor_descent(b"child", false), Some(false));
}

#[test]
fn descriptor_mkdir_keeps_only_an_explicit_existing_entry() {
    assert!(descriptor_mkdir_existing(Some(libc::EEXIST), libc::EEXIST));
    assert!(!descriptor_mkdir_existing(Some(libc::ENOTDIR), libc::EEXIST));
    assert!(!descriptor_mkdir_existing(None, libc::EEXIST));
}

#[test]
fn descriptor_staging_refuses_foreign_and_shared_writable_parents() {
    assert!(descriptor_staging_policy(0o644, 0o755, 10, 10));
    assert!(!descriptor_staging_policy(0o664, 0o755, 10, 10));
    assert!(!descriptor_staging_policy(0o644, 0o775, 10, 10));
    assert!(!descriptor_staging_policy(0o644, 0o755, 11, 10));
}

#[test]
fn descriptor_restore_mode_requires_a_private_stage() {
    assert_eq!(descriptor_restore_mode(0o100600, 0o104751), Some(0o751));
    assert_eq!(descriptor_restore_mode(0o100640, 0o100751), None);
    assert_eq!(descriptor_restore_mode(0o104600, 0o100751), None);
}

#[test]
fn descriptor_publish_mode_matches_the_ordinary_access_bits_exactly() {
    assert!(descriptor_publish_mode(0o100751, 0o104751));
    assert!(!descriptor_publish_mode(0o104751, 0o104751));
    assert!(!descriptor_publish_mode(0o100750, 0o104751));
}

#[test]
fn descriptor_stage_owner_binds_both_ids() {
    let retained = (10, 20);
    assert!(descriptor_stage_owner(retained, retained));
    assert!(!descriptor_stage_owner((11, 20), retained));
    assert!(!descriptor_stage_owner((10, 21), retained));
}

#[test]
fn descriptor_version_rejects_changed_bytes_and_extensions() {
    assert!(descriptor_file_version_matches(b"abc", b"abc"));
    assert!(!descriptor_file_version_matches(b"abd", b"abc"));
    assert!(!descriptor_file_version_matches(b"abcd", b"abc"));
}

#[test]
fn descriptor_file_size_includes_the_limit() {
    assert!(descriptor_file_size_allowed(63, 63));
    assert!(!descriptor_file_size_allowed(64, 63));
}

#[test]
fn descriptor_probe_reads_one_byte_above_the_limit() {
    assert_eq!(descriptor_read_probe(0), 1);
    assert_eq!(descriptor_read_probe(u64::MAX - 1), u64::MAX);
}

#[test]
fn agent_file_reads_require_positive_bounds() {
    assert!(!agent_file_read_bound(0, 8));
    assert!(agent_file_read_bound(1, 8));
    assert!(agent_file_read_bound(8, 8));
    assert!(!agent_file_read_bound(9, 8));
}

#[test]
fn agent_file_directory_writes_reject_content_or_versions() {
    use AgentFileWriteIntent::*;
    assert!(matches!(agent_file_write_intent(false, 1, Some(b"")), File));
    assert!(matches!(agent_file_write_intent(true, 0, None), Directory));
    assert!(matches!(agent_file_write_intent(true, 1, None), RefuseDirectoryContent));
    assert!(matches!(agent_file_write_intent(true, 0, Some(b"")), RefuseDirectoryContent));
}

#[test]
fn agent_file_version_replay_precedes_expected_version() {
    use AgentFileVersion::*;
    assert!(matches!(agent_file_version(Some(b"now"), b"now", Some(b"old")), Replay));
    assert!(matches!(agent_file_version(Some(b"now"), b"new", Some(b"now")), Write));
    assert!(matches!(agent_file_version(Some(b"now"), b"new", None), Occupied));
    assert!(matches!(agent_file_version(Some(b"now"), b"new", Some(b"no")), Changed));
    assert!(matches!(agent_file_version(None, b"new", Some(b"now")), Changed));
    assert!(matches!(agent_file_version(None, b"new", None), Write));
}

#[test]
fn agent_file_publication_keeps_the_retained_handle_and_target() {
    use AgentFilePublication::*;
    assert!(matches!(agent_file_publication(Some(7), Some((8, 9))), Verified(7)));
    assert!(matches!(agent_file_publication(None::<i32>, Some((8, 9))), Replace(8, 9)));
    assert!(matches!(agent_file_publication(None::<i32>, None::<(u32, i32)>), Create));
}

#[test]
fn agent_file_staging_applies_native_access_and_ordinary_mode() {
    use AgentFilePublication::*;
    assert_eq!(agent_file_staging(&Verified::<_, i32>(6), 2, 1, 0o600), (2, 0o600));
    assert_eq!(agent_file_staging(&Replace::<i32, _>(0o104755, 7), 2, 1, 0o600), (1, 0o755));
    assert_eq!(agent_file_staging(&Create::<i32, i32>, 2, 1, 0o600), (1, 0o600));
}

#[test]
fn agent_file_listing_keeps_native_kind_and_hidden_name() {
    use AgentFileEntryKind::*;
    assert!(matches!(agent_file_entry_kind(0o040755, 0o170000, 0o040000, 0o100000, 0o120000), Directory));
    assert!(matches!(agent_file_entry_kind(0o100644, 0o170000, 0o040000, 0o100000, 0o120000), Regular));
    assert!(matches!(agent_file_entry_kind(0o120777, 0o170000, 0o040000, 0o100000, 0o120000), Symlink));
    assert!(matches!(agent_file_entry_kind(0o010644, 0o170000, 0o040000, 0o100000, 0o120000), Other));
    assert!(agent_file_hidden(b".entry"));
    assert!(!agent_file_hidden(b"ordinary.txt"));
    assert!(!agent_file_hidden(b""));
    assert_eq!(agent_file_entry_size(-1), 0);
    assert_eq!(agent_file_entry_size(6), 6);
}

#[test]
fn agent_file_error_prioritizes_typed_not_found_and_permission_denied() {
    use AgentFileError::*;
    use AgentFileErrorKind as Kind;
    assert!(matches!(agent_file_error(Kind::Missing, Some(20), 62, 20), Missing));
    assert!(matches!(agent_file_error(Kind::Denied, Some(62), 62, 20), Denied));
    assert!(matches!(agent_file_error(Kind::Other, Some(20), 62, 20), Traversal));
    assert!(matches!(agent_file_error(Kind::Other, Some(62), 62, 20), Traversal));
    assert!(matches!(agent_file_error(Kind::Other, Some(5), 62, 20), Unavailable));
    assert!(matches!(agent_file_error(Kind::Other, None, 62, 20), Unavailable));
}

#[test]
fn agent_file_cleanup_ignores_only_the_exact_missing_code() {
    assert!(!agent_file_cleanup_error(b"file_not_found"));
    assert!(agent_file_cleanup_error(b"file_not_found_later"));
    assert!(agent_file_cleanup_error(b"filesystem_io"));
}

#[test]
fn agent_file_identity_requires_the_validated_owner_and_generation() {
    assert!(!agent_file_identity(None, b"owner", 3));
    assert!(!agent_file_identity(Some((b"owner", 4)), b"owner", 3));
    assert!(!agent_file_identity(Some((b"owner-extra", 3)), b"owner", 3));
    assert!(agent_file_identity(Some((b"owner", 3)), b"owner", 3));
}

#[test]
fn agent_home_parents_require_real_directories() {
    assert_eq!(agent_home_parent::<i32>(Ok(AgentFileEntryKind::Directory)), HomeParent::Directory);
    for kind in [AgentFileEntryKind::Regular, AgentFileEntryKind::Symlink, AgentFileEntryKind::Other] {
        assert_eq!(agent_home_parent::<i32>(Ok(kind)), HomeParent::WrongType);
    }
    assert_eq!(agent_home_parent(Err((HomeIoKind::Missing, 1))), HomeParent::Missing);
    assert_eq!(agent_home_parent(Err((HomeIoKind::Other, 2))), HomeParent::Unavailable(2));
}

#[test]
fn agent_home_presence_distinguishes_absence_and_errors() {
    assert_eq!(agent_home_presence::<i32>(Ok(())), Ok(true));
    assert_eq!(agent_home_presence(Err((HomeIoKind::Missing, 3))), Ok(false));
    assert_eq!(agent_home_presence(Err((HomeIoKind::Other, 4))), Err(4));
    assert!(agent_home_collision(HomeIoKind::Occupied));
    assert!(!agent_home_collision(HomeIoKind::Other));
    assert!(!agent_home_collision(HomeIoKind::Missing));
}

#[test]
fn agent_home_plan_limits_preserve_refusal_order() {
    assert_eq!(agent_home_plan_count(8063, 1, 128, 8192, 128), HomePlanCount::Allowed);
    assert_eq!(agent_home_plan_count(8064, 1, 128, 8192, 128), HomePlanCount::Limit);
    assert_eq!(agent_home_plan_count(0, 0, 129, 8192, 128), HomePlanCount::Limit);
    assert_eq!(agent_home_plan_count(usize::MAX, 1, 0, 8192, 128), HomePlanCount::Overflow);
    assert_eq!(agent_home_plan_count(usize::MAX, 0, 1, 8192, 0), HomePlanCount::Overflow);
    assert_eq!(agent_home_file_bytes(0, 16_777_216, 16_777_216), HomeFileBytes::Total(16_777_216));
    assert_eq!(agent_home_file_bytes(usize::MAX, 16_777_217, 16_777_216), HomeFileBytes::Oversize);
    assert_eq!(agent_home_file_bytes(usize::MAX, 1, 16_777_216), HomeFileBytes::Overflow);
    assert!(agent_home_total_bytes(67_108_864, 67_108_864));
    assert!(!agent_home_total_bytes(67_108_865, 67_108_864));
}

#[test]
fn agent_home_stage_names_distinguish_adoption_and_attempts() {
    assert!(agent_home_probe_target(false));
    assert!(!agent_home_probe_target(true));
    assert_eq!(agent_home_stage_suffix(0), None);
    assert_eq!(agent_home_stage_suffix(1), Some(1));
    assert_eq!(agent_home_stage_suffix(u32::MAX), Some(u32::MAX));
}

#[test]
fn agent_home_entries_match_the_exact_planned_kind() {
    use AgentFileEntryKind::{Directory, Other, Regular, Symlink};
    use HomePlannedKind::{File, Skill};
    for (expected, actual) in [(File, Regular), (Skill, Directory), (HomePlannedKind::Symlink, Symlink)] {
        assert!(agent_home_entry_kind(expected, actual));
        assert!(!agent_home_entry_kind(expected, Other));
    }
    assert!(!agent_home_entry_kind(File, Symlink));
    assert!(!agent_home_entry_kind(File, Directory));
    assert!(!agent_home_entry_kind(Skill, Regular));
    assert!(!agent_home_entry_kind(Skill, Symlink));
    assert!(!agent_home_entry_kind(HomePlannedKind::Symlink, Directory));
    assert!(!agent_home_entry_kind(HomePlannedKind::Symlink, Regular));
    assert!(agent_home_plan_slot(None::<u8>));
    assert!(!agent_home_plan_slot(Some(0)));
    assert!(agent_home_link_text(b"../link"));
    assert!(!agent_home_link_text(b""));
    assert!(!agent_home_link_text(b"target\0next"));
}

#[test]
fn agent_home_link_paths_keep_lexical_root_and_components() {
    let home = [Root, Normal(b"home"), Normal(b"agent")];
    let child = [Root, Normal(b"home"), Normal(b"agent"), Normal(b"entry")];
    let adjacent = [Root, Normal(b"home"), Normal(b"agents")];
    assert!(agent_home_lexical_prefix(&child, &home));
    assert!(agent_home_lexical_prefix(&home, &home));
    assert!(!agent_home_lexical_prefix(&adjacent, &home));
    assert!(!agent_home_lexical_prefix(&home, &child));
    assert!(agent_home_lexical_pop(Some(Normal(b"entry"))));
    assert!(!agent_home_lexical_pop(Some(Root)));
    assert!(!agent_home_lexical_pop(None));
}

#[test]
fn agent_home_template_parallelism_and_stage_verification() {
    assert_eq!(agent_home_template_chunk(0), None);
    assert_eq!(agent_home_template_chunk(1), None);
    assert_eq!(agent_home_template_chunk(2), Some(1));
    assert_eq!(agent_home_template_chunk(4), Some(1));
    assert_eq!(agent_home_template_chunk(5), Some(2));
    assert_eq!(agent_home_template_chunk(8), Some(2));
    assert_eq!(agent_home_template_chunk(9), Some(3));
    assert!(agent_home_verify_in_stage(0));
    assert!(!agent_home_verify_in_stage(1));
}

#[test]
fn agent_home_template_selects_only_native_directory_and_file_entries() {
    assert_eq!(agent_home_template_entry(true, true, true), HomeTemplateEntry::SkipSymlink);
    assert_eq!(agent_home_template_entry(false, true, false), HomeTemplateEntry::Traverse);
    assert_eq!(agent_home_template_entry(false, false, true), HomeTemplateEntry::Copy);
    assert_eq!(agent_home_template_entry(false, false, false), HomeTemplateEntry::Skip);
}

#[test]
fn agent_home_template_hardlinks_only_non_database_skills() {
    let skills = Some(Normal(b"skills"));
    assert!(agent_home_template_hardlink(skills, Some(b"readme")));
    assert!(agent_home_template_hardlink(skills, Some(b"readme.db.backup")));
    assert!(!agent_home_template_hardlink(skills, Some(b"store.db")));
    assert!(!agent_home_template_hardlink(skills, Some(b"store.sqlite-wal")));
    assert!(!agent_home_template_hardlink(skills, None));
    assert!(!agent_home_template_hardlink(Some(Normal(b"skills-copy")), Some(b"readme")));
    assert!(!agent_home_template_hardlink(Some(Root), Some(b"readme")));
}

#[test]
fn agent_home_template_keeps_first_copy_or_panic_failure() {
    let failed = agent_home_template_worker(None, Ok::<Result<(), i32>, ()>(Err(3)));
    let later = agent_home_template_worker(failed, Err(()));
    assert_eq!(later, Some(HomeTemplateFailure::Copy(3)));
    let panic = agent_home_template_worker::<i32, _>(None, Err(()));
    let later = agent_home_template_worker(panic, Ok::<Result<(), i32>, ()>(Err(3)));
    assert_eq!(later, Some(HomeTemplateFailure::Panic));
    assert_eq!(agent_home_template_worker::<i32, ()>(None, Ok(Ok(()))), None);
}

#[test]
fn agent_home_template_no_replace_requires_a_ready_winner() {
    assert_eq!(agent_home_template_ready("path", false), None);
    assert_eq!(agent_home_template_ready("path", true), Some("path"));
    assert_eq!(agent_home_template_publish::<i32>(Ok(())), Ok(false));
    assert_eq!(agent_home_template_publish(Err((5, true))), Ok(true));
    assert_eq!(agent_home_template_publish(Err((5, false))), Err(5));
}

#[test]
fn checkpoint_capture_bounds_and_native_io_counts() {
    assert!(checkpoint_capture_room(5, 3, 8));
    assert!(!checkpoint_capture_room(5, 4, 8));
    assert!(!checkpoint_capture_room(u64::MAX, 1, u64::MAX - 1));
    assert!(checkpoint_capture_room(u64::MAX, 1, u64::MAX));
    assert!(checkpoint_capture_eof(0));
    assert!(!checkpoint_capture_eof(1));
    assert_eq!(checkpoint_capture_written(5, 3), Some(8));
    assert_eq!(checkpoint_capture_written(u64::MAX, 1), None);
}

#[test]
fn checkpoint_capture_binds_native_type_extent_and_digest() {
    assert!(checkpoint_capture_source(AgentFileEntryKind::Regular, 8, 8));
    assert!(!checkpoint_capture_source(AgentFileEntryKind::Regular, 9, 8));
    assert!(!checkpoint_capture_source(AgentFileEntryKind::Symlink, 8, 8));
    assert!(checkpoint_capture_copy(8, 8, b"digest", Some(b"digest")));
    assert!(!checkpoint_capture_copy(7, 8, b"digest", Some(b"digest")));
    assert!(!checkpoint_capture_copy(8, 8, b"digest", Some(b"differ")));
    assert!(!checkpoint_capture_copy(8, 8, b"digest", None));
}

#[test]
fn checkpoint_capture_temporary_effect_and_clock_default() {
    assert!(matches!(checkpoint_capture_temporary(true), CheckpointTemporaryRemoval::Directory));
    assert!(matches!(checkpoint_capture_temporary(false), CheckpointTemporaryRemoval::File));
    assert_eq!(checkpoint_capture_timestamp(None), 0);
    assert_eq!(checkpoint_capture_timestamp(Some(42)), 42);
}

#[test]
fn checkpoint_capture_exclusions_compare_complete_paths() {
    let root = [Normal(b"agent")];
    let child = [Normal(b"agent"), Normal(b"file")];
    assert!(checkpoint_capture_path_equal(&root, &root));
    assert!(!checkpoint_capture_path_equal(&root, &child));
    assert!(!checkpoint_capture_path_equal(&child, &root));
    assert!(!checkpoint_capture_path_equal(&root, &[Normal(b"agents")]));
}

#[test]
fn repository_commit_identifiers_and_selected_authority() {
    for valid in [vec![b'a'; 40], vec![b'0'; 64]] {
        assert!(repository_commit_text(&valid));
    }
    for invalid in [vec![b'a'; 39], vec![b'A'; 40], vec![b'z'; 40], vec![b'a'; 41], vec![b'a'; 65]] {
        assert!(!repository_commit_text(&invalid));
    }
    assert!(repository_retained_bytes(None, b"root"));
    assert!(repository_retained_bytes(Some(b"root"), b"root"));
    assert!(!repository_retained_bytes(Some(b"root"), b"other"));
    assert!(matches!(repository_public_admission(true, Some(b"old"), b"new"), RepositoryPublicAdmission::SelectedConnection));
    assert!(matches!(repository_public_admission(false, Some(b"old"), b"new"), RepositoryPublicAdmission::DifferentCommit));
    assert!(matches!(repository_public_admission(false, Some(b"new"), b"new"), RepositoryPublicAdmission::Allowed));
    assert!(!repository_selected_binding(true, None, b"commit"));
    assert!(!repository_selected_binding(true, Some(b"old"), b"new"));
    assert!(repository_selected_binding(true, Some(b"new"), b"new"));
    assert!(repository_selected_binding(false, None, b"commit"));
    assert_eq!(repository_reference(Some("topic"), Some("main")), Some("topic"));
    assert_eq!(repository_reference(None, Some("main")), Some("main"));
    assert_eq!(repository_reference(None, Some("")), None);
    assert!(repository_source_pin(AgentFileEntryKind::Regular, 64));
    assert!(!repository_source_pin(AgentFileEntryKind::Regular, 65));
    assert!(!repository_source_pin(AgentFileEntryKind::Symlink, 64));
}

#[test]
fn repository_read_status_preserves_public_and_connected_precedence() {
    use RepositoryHttpRead::*;
    assert_eq!(repository_http_read(199, false), Unavailable);
    assert_eq!(repository_http_read(200, false), Read);
    assert_eq!(repository_http_read(299, false), Read);
    assert_eq!(repository_http_read(300, false), Unavailable);
    assert_eq!(repository_http_read(200, true), Read);
    assert_eq!(repository_http_read(201, true), Unavailable);
    for status in [401, 403, 404, 410] {
        assert_eq!(repository_http_read(status, true), PublicGone);
    }
    for status in [401, 403] {
        assert_eq!(repository_http_read(status, false), Connection);
    }
    for status in [404, 409, 422] {
        assert_eq!(repository_http_read(status, false), Missing);
    }
}

#[test]
fn repository_archive_modes_and_extent_are_exact() {
    for kind in [0, 0o040000, 0o100000, 0o120000] {
        assert!(repository_archive_mode(kind | 0o644));
    }
    for kind in [0o010000, 0o020000, 0o060000, 0o140000] {
        assert!(!repository_archive_mode(kind | 0o644));
    }
    assert_eq!(repository_archive_default_mode(None, true), 0o040755);
    assert_eq!(repository_archive_default_mode(None, false), 0o100644);
    assert_eq!(repository_archive_default_mode(Some(0o120777), false), 0o120777);
    assert!(repository_archive_link(0o120777));
    assert!(!repository_archive_link(0o100777));
    assert_eq!(repository_archive_permissions(0o100640), 0o644);
    assert_eq!(repository_archive_permissions(0o100001), 0o755);
    assert!(repository_archive_extent(8, 8));
    assert!(!repository_archive_extent(7, 8));
    assert!(!repository_archive_extent(9, 8));
}

#[test]
fn repository_archive_paths_keep_root_and_metadata_guards() {
    use RepositoryArchivePath::*;
    for reserved in [b".git".as_slice(), b".GiT", b".GIT"] {
        assert!(repository_git_component(reserved));
    }
    for allowed in [b".gitx".as_slice(), b"git", b".gitmodules"] {
        assert!(!repository_git_component(allowed));
    }
    assert_eq!(repository_archive_path(b"", true), Root);
    assert_eq!(repository_archive_path(b"", false), InvalidRoot);
    assert_eq!(repository_archive_path(b".cma-source-pin", false), SourcePin);
    assert_eq!(repository_archive_path(b".gitmodules", false), Submodules);
    assert_eq!(repository_archive_path(b"nested/.gitmodules", false), Entry);
}

#[test]
fn repository_archive_shadows_precede_directory_links() {
    use RepositoryArchivePlacement::*;
    assert_eq!(repository_archive_placement(&[Some(true), Some(false)], 0o120777, true), Shadowed);
    assert_eq!(repository_archive_placement(&[Some(false)], 0o100644, false), Shadowed);
    assert_eq!(repository_archive_placement(&[None, Some(true)], 0o120777, true), DirectoryLink);
    assert_eq!(repository_archive_placement(&[None, Some(true)], 0o040755, true), Accepted);
    assert_eq!(repository_archive_placement(&[], 0o120777, false), Accepted);
}

#[test]
fn workspace_removal_distinguishes_original_and_successor() {
    use WorkspaceLocation::*;
    assert_eq!(workspace_removal_location(None, b"expected", 0), Absent);
    assert_eq!(workspace_removal_location(Some(b"expected"), b"expected", 2), Original);
    assert_eq!(workspace_removal_location(Some(b"other"), b"expected", 0), Successor);
    assert_eq!(workspace_removal_location(Some(b"other"), b"expected", 1), Unexpected);
    assert_eq!(workspace_removal_location(Some(b"other"), b"expected", 2), Unexpected);
    assert!(!workspace_removal_ambiguous(None::<i32>));
    assert!(workspace_removal_ambiguous(Some(0)));
}

#[test]
fn workspace_removal_binds_directory_marker_and_mount() {
    assert!(workspace_removal_parent(HomeParent::<i32>::Directory));
    assert!(!workspace_removal_parent(HomeParent::<i32>::Missing));
    assert!(!workspace_removal_parent(HomeParent::<i32>::WrongType));
    assert!(!workspace_removal_parent(HomeParent::Unavailable(5)));
    assert!(workspace_removal_directory(AgentFileEntryKind::Directory));
    assert!(!workspace_removal_directory(AgentFileEntryKind::Symlink));
    assert!(!workspace_removal_directory(AgentFileEntryKind::Regular));
    assert!(!workspace_removal_directory(AgentFileEntryKind::Other));
    assert!(workspace_removal_identity(7, 7));
    assert!(!workspace_removal_identity(7, 8));
    assert!(workspace_removal_marker(AgentFileEntryKind::Regular, 64));
    assert!(!workspace_removal_marker(AgentFileEntryKind::Regular, 65));
    assert!(!workspace_removal_marker(AgentFileEntryKind::Symlink, 64));
    assert!(workspace_removal_component(Normal(b"child")));
    assert!(!workspace_removal_component(PathPart::Parent));
    assert!(!workspace_removal_component(Root));
}

#[test]
fn workspace_removal_trash_namespace_and_artifact() {
    assert_eq!(workspace_removal_prefix(true, Some("name")), WorkspaceTrashPrefix::Held);
    assert_eq!(workspace_removal_prefix(false, Some("name")), WorkspaceTrashPrefix::Workspace("name"));
    assert_eq!(workspace_removal_prefix(false, None), WorkspaceTrashPrefix::Legacy);
    assert_eq!(workspace_removal_artifact(AgentFileEntryKind::Directory), Some(true));
    assert_eq!(workspace_removal_artifact(AgentFileEntryKind::Regular), Some(false));
    assert_eq!(workspace_removal_artifact(AgentFileEntryKind::Symlink), None);
    assert!(!workspace_removal_digest(63));
    assert!(workspace_removal_digest(64));
    assert!(!workspace_removal_digest(65));
}

#[test]
fn workspace_removal_recorded_source_is_scope_bound() {
    let live = [Normal(b"live")];
    let preparing = [Normal(b".cma"), Normal(b"preparing"), Normal(b"original")];
    let removing = [Normal(b".cma"), Normal(b"removing"), Normal(b"original")];
    let successor = [Normal(b".cma"), Normal(b"removing"), Normal(b"successor")];
    assert!(workspace_removal_source(false, &live, &live, &preparing, &removing));
    assert!(!workspace_removal_source(false, &preparing, &live, &preparing, &removing));
    assert!(workspace_removal_source(true, &preparing, &live, &preparing, &removing));
    assert!(workspace_removal_source(true, &removing, &live, &preparing, &removing));
    assert!(!workspace_removal_source(true, &successor, &live, &preparing, &removing));
    assert_eq!(workspace_removal_record_source(false, None, "current"), Some("current"));
    assert_eq!(workspace_removal_record_source(true, None, "current"), None);
    assert_eq!(workspace_removal_record_source(true, Some("saved"), "current"), Some("saved"));
    assert!(workspace_removal_inspection(true));
    assert!(!workspace_removal_inspection(false));
    assert_eq!(workspace_removal_live(Presence::Original, "current"), Some("current"));
    assert_eq!(workspace_removal_live(Presence::Absent, "current"), None);
    assert_eq!(workspace_removal_live(Presence::Successor, "current"), None);
}

#[test]
fn workspace_removal_trash_name_offsets() {
    use WorkspaceTrashName::*;
    let digest = "a".repeat(64);
    for operation in ["", "op-with-hyphens", "é"] {
        let name = format!("workspace-{digest}-{operation}");
        assert_eq!(workspace_removal_trash_name(name.as_bytes()), Workspace {
            digest_start: 10, digest_end: 74, operation_start: 75,
        });
    }
    for malformed in [
        format!("workspace-{}-op", "a".repeat(63)),
        format!("workspace-{}-op", "a".repeat(65)),
        format!("workspace-{digest}"),
        format!("workspace-a-{}-op", "a".repeat(62)),
        format!("Workspace-{digest}-op"),
    ] {
        assert_eq!(workspace_removal_trash_name(malformed.as_bytes()), Legacy);
    }
    assert_eq!(workspace_removal_trash_name(b"~artifact-"), Artifact { operation_start: 10 });
    assert_eq!(workspace_removal_trash_name(b"~artifact-op"), Artifact { operation_start: 10 });
    assert_eq!(workspace_removal_trash_name(b"~artifact"), Legacy);
    assert_eq!(workspace_removal_trash_name(b"legacy"), Legacy);
}

#[test]
fn workspace_trash_requires_exact_native_identity() {
    use AgentFileEntryKind::{Directory, Symlink};
    assert!(workspace_trash_owned(Directory, 7, 9, 7, 9));
    assert!(!workspace_trash_owned(Directory, 7, 9, 8, 9));
    assert!(!workspace_trash_owned(Directory, 7, 9, 7, 10));
    assert!(!workspace_trash_owned(Symlink, 7, 9, 7, 9));
    assert!(!workspace_trash_identity_probe(0));
    assert!(workspace_trash_identity_probe(1));
    assert!(!workspace_trash_identity_probe(2));
    assert!(workspace_trash_relative(&[Normal(b"workspace"), Normal(b".trash")]));
    assert!(workspace_trash_relative(&[Normal(b".trash-archive")]));
    assert!(!workspace_trash_relative(&[Normal(b".trash"), Normal(b"owned")]));
}

#[test]
fn workspace_trash_keeps_original_record_scope() {
    assert!(workspace_trash_record(b"op", b"id", b"name", b"op", b"id", b"name"));
    assert!(!workspace_trash_record(b"op", b"id", b"name", b"new", b"id", b"name"));
    assert!(!workspace_trash_record(b"op", b"id", b"name", b"op", b"new", b"name"));
    assert!(!workspace_trash_record(b"op", b"id", b"name", b"op", b"id", b"new"));
    assert_eq!(workspace_trash_record_prefix(false), "");
    assert_eq!(workspace_trash_record_prefix(true), "historical-");
    assert!(workspace_trash_successor(true, Presence::Successor));
    assert!(!workspace_trash_successor(false, Presence::Successor));
    assert!(!workspace_trash_successor(true, Presence::Absent));
    assert!(workspace_trash_release(Presence::Absent));
    assert!(workspace_trash_release(Presence::Successor));
    assert!(!workspace_trash_release(Presence::Original));
    assert!(workspace_trash_mismatch(b"workspace_incarnation_mismatch"));
    assert!(!workspace_trash_mismatch(b"workspace_incarnation_unknown"));
}

#[test]
fn workspace_trash_absence_is_the_only_io_fallback() {
    assert_eq!(workspace_trash_move::<_, i32>(Ok(9)), Ok(Some(9)));
    assert_eq!(workspace_trash_move::<i32, _>(Err((HomeIoKind::Missing, 8))), Ok(None));
    assert_eq!(workspace_trash_move::<i32, _>(Err((HomeIoKind::Occupied, 7))), Err(7));
    assert_eq!(workspace_trash_move::<i32, _>(Err((HomeIoKind::Other, 6))), Err(6));
}

#[test]
fn workspace_trash_verified_move_after_rename() {
    use AgentFileEntryKind::{Directory, Symlink};
    use WorkspaceTrashAfterRename::{Preserve, Refuse, Restore};
    assert_eq!(workspace_trash_after_rename(Directory, 7, 9, 7, 9, None, None), Preserve);
    assert_eq!(workspace_trash_after_rename(Directory, 7, 9, 7, 9, Some("id"), Some((Directory, 7, 9))), Preserve);
    assert_eq!(workspace_trash_after_rename(Directory, 7, 9, 7, 9, Some("id"), Some((Directory, 7, 10))), Restore);
    assert_eq!(workspace_trash_after_rename(Directory, 7, 9, 7, 9, Some("id"), None), Restore);
    assert_eq!(workspace_trash_after_rename(Symlink, 7, 9, 7, 9, Some("id"), None), Refuse);
    assert_eq!(workspace_trash_after_rename(Directory, 7, 9, 7, 10, None, None), Refuse);
    let reclaim = &[Normal(b"trash"), Normal(b".reclaim")];
    let ready = &[Normal(b"trash"), Normal(b"ready")];
    assert!(workspace_trash_authorization(Directory, 7, 9, 7, 9, reclaim, reclaim));
    assert!(!workspace_trash_authorization(Directory, 7, 9, 7, 9, ready, reclaim));
    assert!(!workspace_trash_authorization(Directory, 7, 9, 7, 10, reclaim, reclaim));
}

#[test]
fn workspace_trash_preserves_replay_and_release_order() {
    assert_eq!(workspace_trash_release_order("held", "legacy"), ["held", "legacy"]);
    assert_eq!(workspace_trash_replay_order("ready", "reclaim", Some("legacy")), [
        Some("ready"), Some("reclaim"), Some("legacy"),
    ]);
    assert_eq!(workspace_trash_replay_order("ready", "reclaim", None), [
        Some("ready"), Some("reclaim"), None,
    ]);
    assert!(workspace_trash_resume(false));
    assert!(!workspace_trash_resume(true));
}

#[test]
fn workspace_checkout_requires_affirmative_absence() {
    assert!(workspace_unpublished::<i32>(Ok(Presence::Absent)));
    assert!(workspace_unpublished::<i32>(Ok(Presence::Successor)));
    assert!(!workspace_unpublished::<i32>(Ok(Presence::Original)));
    assert!(!workspace_unpublished(Err(5)));
    assert_eq!(workspace_checkpoint_inode(None, 7), Ok(None));
    assert_eq!(workspace_checkpoint_inode(Some((3, 7)), 7), Ok(Some(3)));
    assert_eq!(workspace_checkpoint_inode(Some((3, 7)), 8), Err(()));
    assert!(workspace_staged_source(None, None));
    assert!(workspace_staged_source(Some(b"expected"), Some(b"expected")));
    assert!(!workspace_staged_source(None, Some(b"expected")));
    assert!(!workspace_staged_source(Some(b"actual"), Some(b"expected")));
}

#[test]
fn workspace_staging_guards_publication() {
    use WorkspaceStagingPhase::{Cloned, Published, SetupDone};
    use WorkspaceStagingPublication::{FinishSetup, Refuse, VerifyPublished};
    assert_eq!(workspace_staging_publication(Cloned), Refuse);
    assert_eq!(workspace_staging_publication(SetupDone), FinishSetup);
    assert_eq!(workspace_staging_publication(Published), VerifyPublished);
    assert!(workspace_staging_phase(Cloned, true, 5, &[]));
    assert!(!workspace_staging_phase(Published, true, 0, &[]));
    assert!(!workspace_staging_phase(Published, false, 1, &[]));
    assert!(workspace_staging_phase(Published, false, 0, &[]));
    assert_eq!(workspace_staging_clear::<i32>(None), Err(None));
    assert_eq!(workspace_staging_clear::<i32>(Some(Ok(AgentFileEntryKind::Symlink))), Ok(Some(false)));
    assert_eq!(workspace_staging_clear::<i32>(Some(Ok(AgentFileEntryKind::Directory))), Ok(Some(true)));
    assert_eq!(workspace_staging_clear(Some(Err((HomeIoKind::Missing, 5)))), Ok(None));
    assert_eq!(workspace_staging_clear(Some(Err((HomeIoKind::Other, 5)))), Err(Some(5)));
}

#[test]
fn workspace_staging_preserves_hex_and_receipt_coordinates() {
    assert!(workspace_staging_commit(&[b'A'; 40]));
    assert!(workspace_staging_commit(&[b'f'; 64]));
    assert!(!workspace_staging_commit(&[b'G'; 40]));
    assert!(!workspace_staging_commit(&[b'a'; 39]));
    let receipt = |index, exit_code, stderr| WorkspaceStagingCommand {
        index, exit_code, stdout: &[b'f'; 64], stderr,
    };
    use WorkspaceStagingPhase::{Cloned, SetupDone};
    assert!(workspace_staging_phase(SetupDone, false, 1, &[receipt(0, 0, &[b'F'; 64])]));
    assert!(!workspace_staging_phase(SetupDone, false, 1, &[receipt(1, 0, &[b'F'; 64])]));
    assert!(!workspace_staging_phase(SetupDone, false, 1, &[receipt(0, 1, &[b'F'; 64])]));
    assert!(!workspace_staging_phase(SetupDone, false, 1, &[receipt(0, 0, &[b'F'; 40])]));
    assert!(!workspace_staging_phase(Cloned, false, 1, &[receipt(0, 0, &[b'F'; 64])]));
}

#[test]
fn git_launcher_keeps_the_source_boundary() {
    for key in [b"GIT_".as_slice(), b"GIT_CONFIG_COUNT", b"GIT_DIR"] {
        assert!(!git_inherited_key(key));
    }
    for key in [b"GIT".as_slice(), b"git_DIR", b"HTTPS_PROXY", b"PATH"] {
        assert!(git_inherited_key(key));
    }
    assert_eq!(git_source_config(false), ("2", None));
    assert_eq!(
        git_source_config(true),
        ("3", Some(("protocol.file.allow", "always")))
    );
    assert_eq!((git_deadline(false), git_deadline(true)), (120, 600));
}

#[test]
fn git_output_preserves_eof_and_diagnostics() {
    assert_eq!(git_output_chunk(65535, 2), Some(1));
    assert_eq!(git_output_chunk(65536, 1), Some(0));
    assert_eq!(git_output_chunk(65537, 1), Some(0));
    assert_eq!(git_output_chunk(65536, 0), None);
    assert_eq!(git_output_character('\u{1f}'), ' ');
    assert_eq!(git_output_character(' '), ' ');
    assert_eq!(git_output_character('~'), '~');
    assert_eq!(git_output_character('\u{7f}'), ' ');
    assert_eq!(git_output_character('\u{9f}'), ' ');
    assert_eq!(git_output_character('\u{a0}'), '\u{a0}');
    assert_eq!(git_exit(true, b"info"), GitExit::Success);
    assert_eq!(git_exit(false, b""), GitExit::Failure);
    assert_eq!(git_exit(false, b"oops"), GitExit::FailureWithDiagnostic);
    assert_eq!(git_output_operation(true), "join");
    assert_eq!(git_output_operation(false), "read");
}

#[test]
fn git_sessions_target_only_a_recorded_positive_leader() {
    assert!(!git_session_started(-1));
    assert!(git_session_started(1));
    assert_eq!(git_session_group(None), None);
    assert_eq!(git_session_group(Some(0)), None);
    assert_eq!(git_session_group(Some(1)), Some(-1));
    assert_eq!(git_session_group(Some(2147483647)), Some(-2147483647));
    assert_eq!(git_session_group(Some(2147483648)), None);
}

#[test]
fn git_loose_reference_preserves_scope() {
    assert!(git_retained_directory::<u8>(Ok(true)));
    assert!(!git_retained_directory::<u8>(Ok(false)));
    assert!(!git_retained_directory(Err(9u8)));
    assert_eq!(git_loose_selector(b"HEAD"), GitLooseSelector::Head);
    assert_eq!(git_loose_selector(b"HEADx"), GitLooseSelector::Refuse);
    assert_eq!(git_loose_selector(b"refs/heads/"), GitLooseSelector::Branch);
    assert_eq!(git_loose_selector(b"refs/tags/main"), GitLooseSelector::Refuse);
    assert_eq!(git_loose_selector(&[b'a'; 40]), GitLooseSelector::Object);
    assert_eq!(git_loose_selector(&[b'F'; 40]), GitLooseSelector::Refuse);
    assert_eq!(git_symbolic_ref(b"ref: refs/"), Some(5));
    assert_eq!(git_symbolic_ref(b"ref: HEAD"), None);
    assert_eq!(git_loose_ref_limit(), 4);
    assert!(git_ref_components(&[Normal(b"refs"), Normal(b"head")]));
    assert!(!git_ref_components(&[Normal(b"refs"), PathPart::Parent]));
    assert_eq!(git_loose_file(true, 256), Some((256, 257)));
    assert_eq!(git_loose_file(true, 257), None);
    assert_eq!(git_loose_file(false, 0), None);
    assert!(git_object_header::<u8>(Ok(()), b"commit "));
    assert!(!git_object_header::<u8>(Ok(()), b"commit"));
    assert!(!git_object_header(Err(7u8), b"commit "));
    assert_eq!(git_worktree_admin(b"gitdir: /admin"), Some(8));
    assert_eq!(git_worktree_admin(b"gitdir:/admin"), None);
}

#[test]
fn worktree_names_require_the_exact_native_layout() {
    let home = [Root, Normal(b"home")];
    let names = [home[0], home[1], Normal(b"project"), Normal(b".worktrees"), Normal(b"agent")];
    assert_eq!(
        worktree_relative_names(&home, &names),
        Some((b"project".as_slice(), b"agent".as_slice()))
    );
    assert_eq!(worktree_relative_names(&[Root, Normal(b"foreign")], &names), None);
    let mut wrong_directory = names;
    wrong_directory[3] = Normal(b".worktrees2");
    assert_eq!(worktree_relative_names(&home, &wrong_directory), None);
    let mut parent = names;
    parent[2] = PathPart::Parent;
    assert_eq!(worktree_relative_names(&home, &parent), None);
    assert_eq!(worktree_relative_names(&home, &names[..4]), None);

    let commit = [b'a'; 40];
    assert_eq!(worktree_base(true, &commit), WorktreeBase::Resolved);
    assert_eq!(
        worktree_base(false, &commit),
        WorktreeBase::ResolveAndCheckBranch
    );
    assert_eq!(worktree_base(true, b"HEAD"), WorktreeBase::ResolveStaged);
    assert_eq!(
        worktree_base(true, &[b'A'; 40]),
        WorktreeBase::ResolveStaged
    );
}

#[test]
fn worktree_link_requires_native_regular_evidence() {
    use AgentFileEntryKind::{Directory, Regular, Symlink};
    assert_eq!(worktree_regular_file::<u8>(Ok(Regular)), Ok(true));
    assert_eq!(worktree_regular_file::<u8>(Ok(Symlink)), Ok(false));
    assert_eq!(worktree_regular_file::<u8>(Ok(Directory)), Ok(false));
    assert_eq!(
        worktree_regular_file(Err((HomeIoKind::Missing, 1))),
        Ok(false)
    );
    assert_eq!(worktree_regular_file(Err((HomeIoKind::Other, 2))), Err(2));
}

#[test]
fn worktree_retry_retains_the_first_failure_and_staging_scope() {
    assert!(matches!(
        worktree_reservation::<u8, u16>(Ok(1)),
        WorktreeReservation::Reserved
    ));
    assert!(matches!(
        worktree_reservation::<u8, u16>(Err(2)),
        WorktreeReservation::InspectExisting(2)
    ));
    assert_eq!(worktree_retry_reference(Ok(true), 3), Ok(()));
    assert_eq!(worktree_retry_reference(Ok(false), 3), Err(3));
    assert_eq!(worktree_retry_reference(Err(4), 3), Err(4));
    assert_eq!(worktree_checkout::<u8, u16>(true, Err(5)), Err((false, 5)));
    assert_eq!(worktree_checkout::<u8, u16>(false, Err(5)), Err((true, 5)));
    assert_eq!(worktree_checkout::<u8, u16>(true, Ok(6)), Ok(6));
}

#[test]
fn snapshot_export_custody_binds_the_source_mounts() {
    assert!(!snapshot_export_arguments(1));
    assert!(snapshot_export_arguments(2));
    assert!(!snapshot_export_arguments(3));

    let source = [Root, Normal(b"home")];
    let child = [Root, Normal(b"home"), Normal(b"export")];
    let sibling = [Root, Normal(b"home-export")];
    assert!(!snapshot_export_separate(&source, &source));
    assert!(!snapshot_export_separate(&source, &child));
    assert!(!snapshot_export_separate(&child, &source));
    assert!(snapshot_export_separate(&source, &sibling));

    assert!(snapshot_export_mount(SnapshotExportMount::Source, true));
    assert!(!snapshot_export_mount(SnapshotExportMount::Source, false));
    assert!(!snapshot_export_mount(SnapshotExportMount::Output, true));
    assert!(snapshot_export_mount(SnapshotExportMount::Output, false));

    assert!(snapshot_export_source((b"source", 1), (b"source", 1)));
    assert!(!snapshot_export_source((b"source", 1), (b"source", 2)));
    assert!(!snapshot_export_source((b"source", 1), (b"other", 1)));
    assert!(snapshot_export_home(Some(b"a"), b"a"));
    assert!(!snapshot_export_home(Some(b"b"), b"a"));
    assert!(!snapshot_export_home(None, b"a"));

    assert!(snapshot_export_read_only(3, 1));
    assert!(!snapshot_export_read_only(2, 1));
}

#[test]
fn snapshot_export_custody_requires_native_slot_evidence() {
    assert!(snapshot_export_slot(true, false, 255, 256));
    assert!(!snapshot_export_slot(true, false, 256, 256));
    assert!(!snapshot_export_slot(false, false, 0, 256));
    assert!(!snapshot_export_slot(true, true, 0, 256));
}

#[test]
fn snapshot_export_custody_preserves_io_outcomes() {
    assert_eq!(snapshot_export_open::<u8, u16>(Ok(1)), Ok(Some(1)));
    assert_eq!(
        snapshot_export_open::<u8, u16>(Err((HomeIoKind::Missing, 2))),
        Ok(None)
    );
    assert_eq!(
        snapshot_export_open::<u8, u16>(Err((HomeIoKind::Other, 3))),
        Err(3)
    );
    assert_eq!(snapshot_export_link::<u16>(Ok(())), Ok(None));
    assert_eq!(
        snapshot_export_link(Err((HomeIoKind::Occupied, 1))),
        Ok(Some(1))
    );
    assert_eq!(snapshot_export_link(Err((HomeIoKind::Missing, 2))), Err(2));
    assert_eq!(snapshot_export_record(None, &1u16, u16::eq), SnapshotExportRecord::Publish);
    assert_eq!(snapshot_export_record(Some(&1u16), &1u16, u16::eq), SnapshotExportRecord::Replay);
    assert_eq!(snapshot_export_record(Some(&2u16), &1u16, u16::eq), SnapshotExportRecord::Refuse);
}
