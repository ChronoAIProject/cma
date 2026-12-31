use cma_runtime::ledger_import_inventory::{
    GenerationDirectory, InventoryKind, InventoryName, canonical_journal_name,
    inventory_generation_directory, inventory_metadata_row_fits, inventory_record_limit,
    inventory_record_name, inventory_temporary_name,
};
use cma_runtime::ledger_import_inventory::{
    InventoryWriterEntry, inventory_archive_stamp_matches, inventory_foreign_ledger_format,
    inventory_generation_child, inventory_lookup, inventory_root_identity_matches,
    inventory_scan_origin_is_present, inventory_writer_entry,
};
use cma_runtime::ledger_import_io::Identity;

#[test]
fn limits_follow_the_original_record_kind() {
    for (kind, expected) in [
        (InventoryKind::Authority, 7),
        (InventoryKind::Journal, 11),
        (InventoryKind::Workspace, 13),
        (InventoryKind::Installation, 2_097_152),
        (InventoryKind::Ownership, 4096),
    ] {
        assert_eq!(inventory_record_limit(kind, 7, 11, 13), expected);
    }
}

#[test]
fn only_complete_metadata_rows_fit() {
    assert!(inventory_metadata_row_fits(2, 1536));
    assert!(!inventory_metadata_row_fits(3, 1536));
    assert!(!inventory_metadata_row_fits(2, 1535));
    assert!(!inventory_metadata_row_fits(usize::MAX, usize::MAX));
}

#[test]
fn temporary_names_keep_the_legacy_grammar_and_bound() {
    assert!(inventory_temporary_name(b".home-AB..tmp", b".home-", 13));
    assert!(!inventory_temporary_name(b".home-AB..tmp", b".home-", 12));
    assert!(!inventory_temporary_name(b".home-A_B.tmp", b".home-", 42));
    assert!(inventory_temporary_name(b".tmp", b".tmp", 4));
    assert!(!inventory_temporary_name(
        b".home-not-a-suffix.tmp2",
        b".home-",
        42
    ));
}

#[test]
fn record_names_are_bound_to_their_kind() {
    for (kind, canonical, temporary) in [
        (
            InventoryKind::Installation,
            b"install-v2.json".as_slice(),
            b".install-.tmp".as_slice(),
        ),
        (
            InventoryKind::Ownership,
            b"binding.json".as_slice(),
            b".home-.tmp".as_slice(),
        ),
        (
            InventoryKind::Authority,
            b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef.json".as_slice(),
            b".authority-.tmp".as_slice(),
        ),
        (
            InventoryKind::Journal,
            b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef.json".as_slice(),
            b".mutation-journal-.tmp".as_slice(),
        ),
        (
            InventoryKind::Workspace,
            b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef.json".as_slice(),
            b".workspace-journal-.tmp".as_slice(),
        ),
    ] {
        assert!(matches!(
            inventory_record_name(kind, canonical),
            InventoryName::Canonical
        ));
        assert!(matches!(
            inventory_record_name(kind, temporary),
            InventoryName::Temporary
        ));
    }
    assert!(matches!(
        inventory_record_name(InventoryKind::Installation, b"binding.json"),
        InventoryName::Invalid
    ));
    assert!(matches!(
        inventory_record_name(InventoryKind::Journal, b".workspace-journal-.tmp"),
        InventoryName::Invalid
    ));
}

#[test]
fn canonical_journals_require_64_lowercase_hex_digits() {
    assert!(canonical_journal_name(
        b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef.json"
    ));
    assert!(!canonical_journal_name(
        b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdeF.json"
    ));
    assert!(!canonical_journal_name(
        b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcde.json"
    ));
    assert!(!canonical_journal_name(
        b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef.toml"
    ));
}

#[test]
fn generation_names_are_canonical_and_never_ahead() {
    for (raw, current, expected) in [
        (b"process-generation-1".as_slice(), 1, 1),
        (b"process-generation-10", 11, 10),
        (
            b"process-generation-18446744073709551615",
            u64::MAX,
            u64::MAX,
        ),
    ] {
        assert!(
            matches!(inventory_generation_directory(raw, current), GenerationDirectory::Generation(actual) if actual == expected)
        );
    }
    for raw in [
        b"process-generation-".as_slice(),
        b"process-generation-0",
        b"process-generation-01",
        b"process-generation-+1",
        b"process-generation-2",
        b"process-generation-18446744073709551616",
    ] {
        assert!(matches!(
            inventory_generation_directory(raw, 1),
            GenerationDirectory::Invalid
        ));
    }
    assert!(matches!(
        inventory_generation_directory(b"process-generationX-1", 1),
        GenerationDirectory::Other
    ));
    assert!(matches!(
        inventory_generation_directory(b"process-generation-18446744073709551616", u64::MAX),
        GenerationDirectory::Invalid
    ));
}

#[test]
fn inventory_kind_preserves_the_serialized_record_tag() {
    for (kind, tag) in [
        (InventoryKind::Authority, "\"Authority\""),
        (InventoryKind::Journal, "\"Journal\""),
        (InventoryKind::Workspace, "\"Workspace\""),
        (InventoryKind::Installation, "\"Installation\""),
        (InventoryKind::Ownership, "\"Ownership\""),
    ] {
        assert_eq!(serde_json::to_string(&kind).unwrap(), tag);
        assert_eq!(serde_json::from_str::<InventoryKind>(tag).unwrap(), kind);
    }
    assert!(serde_json::from_str::<InventoryKind>("\"workspace\"").is_err());
}

#[test]
fn lookup_requires_the_exact_retained_row() {
    let rows = [17, 29, 43];
    assert_eq!(inventory_lookup(&rows, 1), Some(&29));
    assert_eq!(inventory_lookup(&rows, 3), None);
    assert_eq!(inventory_lookup(&rows, usize::MAX), None);
}

fn source_stamp() -> Identity {
    Identity {
        device: 1,
        inode: 2,
        bytes: 3,
        mode: 0o100400,
        links: 1,
        modified: (5, 6),
        changed: (7, 8),
    }
}

#[test]
fn scan_root_requires_a_present_exact_identity() {
    let root = source_stamp();
    assert!(inventory_root_identity_matches(Some(&root), &root));
    assert!(!inventory_root_identity_matches(None, &root));
    let altered = Identity {
        inode: 9,
        ..source_stamp()
    };
    assert!(!inventory_root_identity_matches(Some(&root), &altered));
}

#[test]
fn archive_stamp_binds_the_size_and_sealed_permissions() {
    let root = source_stamp();
    assert!(inventory_archive_stamp_matches(&root, 3));
    assert!(!inventory_archive_stamp_matches(&root, 4));
    let writable = Identity {
        mode: 0o100600,
        ..source_stamp()
    };
    assert!(!inventory_archive_stamp_matches(&writable, 3));
    let linked = Identity {
        links: 2,
        ..source_stamp()
    };
    assert!(!inventory_archive_stamp_matches(&linked, 3));
}

#[test]
fn origin_requires_both_home_and_nonzero_generation() {
    assert!(inventory_scan_origin_is_present(Some("home"), 1));
    assert!(inventory_scan_origin_is_present(Some(""), u64::MAX));
    assert!(!inventory_scan_origin_is_present(None, 1));
    assert!(!inventory_scan_origin_is_present(Some("home"), 0));
}

#[test]
fn scan_refuses_active_and_staged_v2_names() {
    assert!(inventory_foreign_ledger_format(
        b"mutation-ledger-v2.current"
    ));
    assert!(inventory_foreign_ledger_format(b".mutation-ledger-v2.tmp"));
    assert!(inventory_foreign_ledger_format(b"mutation-ledger-v20"));
    assert!(!inventory_foreign_ledger_format(
        b"legacy-mutation-ledger-v2"
    ));
}

#[test]
fn historical_roots_allow_only_original_child_directories() {
    assert!(inventory_generation_child(b"mutation-authority"));
    assert!(inventory_generation_child(b"runtime-mutations"));
    assert!(!inventory_generation_child(b"runtime-mutations.tmp"));
    assert!(!inventory_generation_child(b"workspace-operations"));
}

#[test]
fn writer_evidence_does_not_accept_the_separate_repair_protocol() {
    assert!(matches!(
        inventory_writer_entry(b"workspace-removal-writer-v1.lock"),
        InventoryWriterEntry::Current
    ));
    assert!(matches!(
        inventory_writer_entry(b"workspace-removal-writer-v1.json"),
        InventoryWriterEntry::Current
    ));
    assert!(matches!(
        inventory_writer_entry(b".workspace-removal-writer-1.tmp"),
        InventoryWriterEntry::Temporary
    ));
    assert!(matches!(
        inventory_writer_entry(b"workspace-removal-current-v1"),
        InventoryWriterEntry::Unsupported
    ));
    assert!(matches!(
        inventory_writer_entry(b"workspace-prepare-recovery"),
        InventoryWriterEntry::Unsupported
    ));
    assert!(matches!(
        inventory_writer_entry(b".workspace-removal-writer-1.tmp2"),
        InventoryWriterEntry::Ignore
    ));
}
