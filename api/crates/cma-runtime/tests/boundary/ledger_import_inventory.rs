use cma_runtime::ledger_import_inventory::{
    GenerationDirectory, InventoryKind, InventoryName, canonical_journal_name,
    inventory_generation_directory, inventory_metadata_row_fits, inventory_record_limit,
    inventory_record_name, inventory_temporary_name,
};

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
