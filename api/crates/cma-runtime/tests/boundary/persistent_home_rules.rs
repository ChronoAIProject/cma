use cma_runtime::persistent_home_rules::{
    fresh_home_binding, home_binding_publish, home_binding_read_limit, home_binding_retry,
    home_binding_size, home_binding_suffix, home_directory, home_generation_matches,
    home_initial_entry, home_initial_writer, home_inventory_index_fits, home_link_action,
    home_read_step, home_record_metadata, home_temporary_name, HomeBindingPublish,
    HomeBindingRecord, HomeDirectoryAction, HomeDirectoryObservation, HomeInitialEntry,
    HomeLinkAction, HomeLinkResult, HomeReadStep, HomeTemporary,
};

#[test]
fn initial_retry_requires_the_entire_decoded_binding() {
    let binding = |restore| HomeBindingRecord {
        version: 2,
        sandbox: b"sandbox",
        home: b"home",
        generation: 7,
        restore,
    };
    assert!(home_binding_retry(Some(binding(None)), binding(None)));
    assert!(home_binding_retry(
        Some(binding(Some((b"a", true)))),
        binding(Some((b"a", true)))
    ));
    assert!(!home_binding_retry(
        Some(binding(Some((b"a", true)))),
        binding(Some((b"a", false)))
    ));
    assert!(!home_binding_retry(
        Some(binding(Some((b"a", true)))),
        binding(Some((b"b", true)))
    ));
    assert!(!home_binding_retry(None, binding(None)));
}

#[test]
fn initial_publication_cannot_replace_the_binding() {
    assert!(matches!(
        home_binding_publish(true, "stage", "binding"),
        HomeBindingPublish::Link("stage", "binding")
    ));
    assert!(matches!(
        home_binding_publish(false, "stage", "binding"),
        HomeBindingPublish::Replace("stage", "binding")
    ));
}

#[test]
fn only_an_existing_binding_permits_readback() {
    assert!(matches!(
        home_link_action(HomeLinkResult::<u8>::Published),
        HomeLinkAction::RemoveStage
    ));
    assert!(matches!(
        home_link_action(HomeLinkResult::Exists(17)),
        HomeLinkAction::InspectBinding(17)
    ));
    assert!(matches!(
        home_link_action(HomeLinkResult::Failed(31)),
        HomeLinkAction::Refuse(31)
    ));
}

#[test]
fn staging_continues_at_the_exact_prefix_boundary() {
    assert_eq!(home_binding_suffix(b"abc", b""), Some(0));
    assert_eq!(home_binding_suffix(b"abc", b"ab"), Some(2));
    assert_eq!(home_binding_suffix(b"abc", b"abc"), Some(3));
    assert_eq!(home_binding_suffix(b"ab", b"abc"), None);
    assert_eq!(home_binding_suffix(b"abc", b"ad"), None);
}

#[test]
fn home_binding_size_has_an_inclusive_limit() {
    assert!(home_binding_size(4096));
    assert!(!home_binding_size(4097));
}

#[test]
fn only_the_exact_generation_owns_the_home() {
    assert!(home_generation_matches(7, 7));
    assert!(!home_generation_matches(6, 7));
    assert!(!home_generation_matches(8, 7));
}

#[test]
fn staged_inventory_keeps_the_canonical_binding() {
    assert!(matches!(
        home_temporary_name(Some(b"binding.json")),
        HomeTemporary::Canonical
    ));
    assert!(matches!(
        home_temporary_name(None),
        HomeTemporary::InvalidEncoding
    ));
    for width in [32, 64] {
        let accepted = format!(".home-{}.tmp", "a".repeat(width));
        assert!(matches!(
            home_temporary_name(Some(accepted.as_bytes())),
            HomeTemporary::Staged
        ));
        let rejected = format!(".home-{}.tmp", "A".repeat(width));
        assert!(matches!(
            home_temporary_name(Some(rejected.as_bytes())),
            HomeTemporary::Unknown
        ));
    }
    assert!(matches!(
        home_temporary_name(Some(b".home-ab.tmp")),
        HomeTemporary::Unknown
    ));
}

#[test]
fn inventory_checks_only_the_first_32_entries() {
    assert!(home_inventory_index_fits(0));
    assert!(home_inventory_index_fits(31));
    assert!(!home_inventory_index_fits(32));
}

#[test]
fn initial_inventory_refuses_unrecognized_directories() {
    assert!(matches!(
        home_initial_entry(b"workspace-removal-writer-v1.lock"),
        HomeInitialEntry::Writer
    ));
    assert!(matches!(
        home_initial_entry(b"home-binding"),
        HomeInitialEntry::Directory
    ));
    assert!(matches!(
        home_initial_entry(b"home-binding.tmp"),
        HomeInitialEntry::Occupied
    ));
}

#[test]
fn binding_metadata_requires_a_bounded_regular_file() {
    assert!(home_record_metadata(true, false, 4096));
    assert!(!home_record_metadata(true, true, 4096));
    assert!(!home_record_metadata(false, false, 4096));
    assert!(!home_record_metadata(true, false, 4097));
}

#[test]
fn binding_read_detects_the_first_overflow_byte() {
    assert_eq!(home_binding_read_limit(), 4097);
}

#[test]
fn only_real_home_directories_can_be_read() {
    assert!(matches!(
        home_directory(HomeDirectoryObservation::<u8>::Found {
            directory: true,
            symlink: false
        }),
        HomeDirectoryAction::Read,
    ));
    assert!(matches!(
        home_directory(HomeDirectoryObservation::<u8>::Found {
            directory: true,
            symlink: true
        }),
        HomeDirectoryAction::Invalid,
    ));
    assert!(matches!(
        home_directory(HomeDirectoryObservation::<u8>::Missing),
        HomeDirectoryAction::Absent
    ));
    assert!(matches!(
        home_directory(HomeDirectoryObservation::Failed(17)),
        HomeDirectoryAction::Failed(17)
    ));
}

#[test]
fn home_read_checks_the_state_root_first() {
    assert!(matches!(
        home_read_step(true, true),
        HomeReadStep::InspectDirectory
    ));
    assert!(matches!(
        home_read_step(false, true),
        HomeReadStep::ReadBinding
    ));
    assert!(matches!(home_read_step(true, false), HomeReadStep::Absent));
    assert!(matches!(home_read_step(false, false), HomeReadStep::Absent));
}

#[test]
fn initial_home_recognizes_only_the_empty_writer_lock() {
    assert!(home_initial_writer(true, false, 0));
    assert!(!home_initial_writer(true, false, 1));
    assert!(!home_initial_writer(true, true, 0));
    assert!(!home_initial_writer(false, false, 0));
}

#[test]
fn fresh_binding_retains_identity_without_restore() {
    let binding = fresh_home_binding::<_, _, u8>("sandbox", "home", 7);
    assert_eq!(
        (
            binding.version,
            binding.sandbox,
            binding.home,
            binding.generation
        ),
        (2, "sandbox", "home", 7)
    );
    assert!(binding.restore.is_none());
}
