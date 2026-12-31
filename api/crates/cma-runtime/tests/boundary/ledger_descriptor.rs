use cma_runtime::ledger_descriptor::*;

#[test]
fn retained_intents_require_exact_bindings() {
    let digest = "a".repeat(64);
    let uppercase = "A".repeat(64);
    assert!(sealed_fresh_intent(1, 4, None, &digest));
    assert!(!sealed_fresh_intent(2, 4, None, &digest));
    assert!(!sealed_fresh_intent(1, 2, None, &digest));
    assert!(!sealed_fresh_intent(1, 4, Some(5), &digest));
    assert!(!sealed_fresh_intent(1, 4, None, &uppercase));
    assert!(historical_fresh_intent(2));
    assert!(!historical_fresh_intent(4));
    assert!(conversion_intent(1, Some(1), &digest));
    assert!(!conversion_intent(1, None, &digest));
    assert!(!conversion_intent(2, Some(1), &digest));
    assert!(!conversion_intent(1, Some(1), &uppercase));
    assert!(descriptor_version(2) && descriptor_version(4));
    assert!(!descriptor_version(3));
    for generation in [5, 6, 7] {
        assert!(descriptor_predecessor(4, 5, 7, generation, &digest));
    }
    assert!(!descriptor_predecessor(2, 5, 7, 5, &digest));
    assert!(!descriptor_predecessor(4, 5, 7, 4, &digest));
    assert!(!descriptor_predecessor(4, 5, 7, 8, &digest));
    assert!(!descriptor_predecessor(4, 5, 7, 5, &uppercase));
    assert!(exact_intent_encoding(
        br#"{"version":1}"#,
        br#"{"version":1}"#
    ));
    assert!(!exact_intent_encoding(
        br#"{"version":1}"#,
        br#"{"version":1} "#
    ));
}

#[test]
fn sqlite_identity_requires_exact_application_version_and_generation() {
    assert!(descriptor_application_matches(0x434d4132));
    assert!(!descriptor_application_matches(0x434d4133));
    assert!(descriptor_database_version_matches(4, 4));
    assert!(!descriptor_database_version_matches(260, 4));
    assert!(!descriptor_database_version_matches(-252, 4));
    assert!(historical_generation_matches(5, 5));
    assert!(!historical_generation_matches(6, 5));
    assert!(!historical_generation_matches(4, 5));
    assert!(descriptor_generation_at_least_birth(5, 5));
    assert!(descriptor_generation_at_least_birth(6, 5));
    assert!(!descriptor_generation_at_least_birth(4, 5));
    assert_eq!(
        descriptor_generation_bytes(&[0, 0, 0, 0, 0, 0, 1, 2], 258),
        Some(258)
    );
    assert_eq!(
        descriptor_generation_bytes(&[0, 0, 0, 0, 0, 0, 1, 2], 259),
        None
    );
    assert_eq!(descriptor_generation_bytes(&[1, 2], 0), None);
    assert_eq!(descriptor_generation_bytes(&[0; 9], 0), None);
    assert_eq!(descriptor_generation_bytes(&[0; 8], 0), Some(0));
    assert_eq!(descriptor_generation_bytes(&[0; 8], 1), None);
    assert_eq!(
        descriptor_generation_bytes(&[255; 8], u64::MAX),
        Some(u64::MAX)
    );
}

#[test]
fn descriptor_bindings_require_the_original_identity() {
    use cma_runtime::filesystem_rules::PathPart;
    let identity = |home| DescriptorIdentity {
        sandbox: "sandbox",
        home,
        admission: "fresh",
        pages: 262_144,
    };
    assert!(descriptor_identity_matches(
        identity("home"),
        identity("home"),
        5,
        5
    ));
    assert!(!descriptor_identity_matches(
        identity("other"),
        identity("home"),
        5,
        5
    ));
    assert!(!descriptor_identity_matches(
        identity("home"),
        identity("home"),
        0,
        5
    ));
    assert!(!descriptor_identity_matches(
        identity("home"),
        identity("home"),
        6,
        5
    ));

    let canonical = "00000000-0000-0000-0000-000000000000";
    assert!(descriptor_store_spelling_matches(
        canonical,
        Some(canonical)
    ));
    assert!(!descriptor_store_spelling_matches(canonical, None));
    assert!(!descriptor_store_spelling_matches(
        "00000000000000000000000000000000",
        Some(canonical)
    ));

    let path = [PathPart::Root, PathPart::Normal(b"state")];
    assert!(descriptor_path_matches(&path, &path));
    assert!(!descriptor_path_matches(&path, &path[..1]));
    assert!(!descriptor_path_matches(
        &path,
        &[PathPart::Root, PathPart::Normal(b"home")]
    ));
}

#[test]
fn historical_schema_is_exact_and_bounded() {
    assert!(historical_schema_field_fits(&"é".repeat(32_768)));
    assert!(!historical_schema_field_fits(&"é".repeat(32_769)));
    let digest = b"891380e99f4c693476399b7b12b753c66ecd78a536208b5850a1df9e8fa873da";
    assert!(historical_schema_digest_matches(digest));
    assert!(!historical_schema_digest_matches(&digest[..63]));
    let mut changed = *digest;
    changed[0] = b'9';
    assert!(!historical_schema_digest_matches(&changed));
}

#[test]
fn historical_barriers_require_exact_paths_names_and_isolation() {
    use cma_runtime::filesystem_rules::PathPart;
    let root: &[PathPart<'_>] = &[PathPart::Root];
    let state: &[PathPart<'_>] = &[PathPart::Root, PathPart::Normal(b"state")];
    assert_eq!(
        barrier_contents(root, &[state, root], b"old", b"live"),
        b"old"
    );
    assert_eq!(barrier_contents(root, &[state], b"old", b"live"), b"live");
    assert_eq!(barrier_contents(root, &[], b"old", b"live"), b"live");
    assert!(barrier_entry_matches(b"mutation-ledger-v2.required.json"));
    assert!(!barrier_entry_matches(b"mutation-ledger-v2.current.json"));
    assert!(barrier_inventory_matches(false));
    assert!(!barrier_inventory_matches(true));
    assert_eq!(
        barrier_publication("parent", "marker", true),
        Some(("parent", "marker"))
    );
    assert_eq!(barrier_publication("parent", "marker", false), None);
}

#[test]
fn fresh_descriptor_and_encoding_keep_original_identity() {
    assert!(fresh_intent_encoding(None).is_none());
    let encoding = fresh_intent_encoding(Some("original")).unwrap();
    assert_eq!((encoding.version, encoding.digest), (1, "original"));
    let roots = ("state", "home path", "transfer");
    assert!(fresh_descriptor::<_, u8>("store".into(), "sandbox", None, roots, 9).is_none());
    let descriptor =
        fresh_descriptor::<_, u8>("store".into(), "sandbox", Some("home"), roots, 9).unwrap();
    assert_eq!(descriptor.store, "store");
    assert_eq!((descriptor.sandbox, descriptor.home), ("sandbox", "home"));
    assert_eq!(
        (
            descriptor.state_root,
            descriptor.home_root,
            descriptor.transfer_root
        ),
        roots
    );
    assert_eq!(
        (
            descriptor.version,
            descriptor.born,
            descriptor.admission,
            descriptor.pages
        ),
        (4, 9, "fresh", 262_144)
    );
    assert!(descriptor.predecessor.is_none());
}

#[test]
fn historical_accounting_refuses_any_prior_effect() {
    let pristine = || HistoricalAccounting {
        rows: 1,
        singleton: 1,
        revision: 0,
        reserved: 0,
        operations: 0,
        authority: 0,
        terminal: 0,
    };
    assert!(unused_historical_ledger(pristine(), [false; 5]));
    for table in 0..5 {
        let mut observations = [false; 5];
        observations[table] = true;
        assert!(!unused_historical_ledger(pristine(), observations));
    }
    for changed in [
        HistoricalAccounting {
            rows: 0,
            ..pristine()
        },
        HistoricalAccounting {
            rows: 2,
            ..pristine()
        },
        HistoricalAccounting {
            singleton: 2,
            ..pristine()
        },
        HistoricalAccounting {
            revision: 1,
            ..pristine()
        },
        HistoricalAccounting {
            reserved: 1,
            ..pristine()
        },
        HistoricalAccounting {
            operations: 1,
            ..pristine()
        },
        HistoricalAccounting {
            authority: 1,
            ..pristine()
        },
        HistoricalAccounting {
            terminal: 1,
            ..pristine()
        },
    ] {
        assert!(!unused_historical_ledger(changed, [false; 5]));
    }
}

#[test]
fn descriptor_marker_plan_preserves_original_order() {
    assert_eq!(historical_descriptor_header::<u64>(), (2, None));
    assert_eq!(
        descriptor_install_parts(),
        ("runtime-state", "mutation-ledger-v2.required.json")
    );
    assert_eq!(
        descriptor_marker_parts(42),
        (
            42,
            ["mutation-authority", "runtime-mutations"],
            "mutation-ledger-v2.required.json"
        )
    );
}
