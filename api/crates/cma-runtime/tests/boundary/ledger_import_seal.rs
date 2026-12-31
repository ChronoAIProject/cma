use cma_runtime::filesystem_rules::PathPart;
use cma_runtime::ledger_import_seal::*;

#[test]
fn seal_requires_the_original_header_pin_and_count() {
    let header = SealHeader {
        format: b"runtime-ledger-plan-seal-v1",
        admission: b"import_held",
        writer_exclusion: b"unproved",
        plan_digest: b"pin",
        files: 3,
    };
    assert!(seal_header_matches(header, b"pin", 3));
    assert!(!seal_header_matches(header, b"pin", 2));
    assert!(!seal_header_matches(header, b"wrong", 3));
    assert!(!seal_header_matches(
        SealHeader {
            writer_exclusion: b"proved",
            ..header
        },
        b"pin",
        3
    ));
}

#[test]
fn plan_must_match_the_independently_pinned_digest() {
    let plan = PlanHeader {
        format: b"runtime-ledger-plan-v1",
        admission: b"import_held",
        writer_exclusion: b"unproved",
        observed_digest: b"pin",
    };
    assert!(seal_plan_header_matches(plan, b"pin"));
    assert!(!seal_plan_header_matches(plan, b"wrong"));
    assert!(!seal_plan_header_matches(
        PlanHeader {
            admission: b"open",
            ..plan
        },
        b"pin"
    ));
    assert!(!seal_plan_header_matches(
        PlanHeader {
            format: b"runtime-ledger-plan-v2",
            ..plan
        },
        b"pin"
    ));
}

#[test]
fn home_identity_and_generation_bind_the_original_sandbox() {
    let original = PlanOrigin {
        sandbox: b"a",
        home: Some(b"b"),
        generation: 7,
    };
    assert!(seal_plan_origin_matches(original, original));
    for different in [
        PlanOrigin {
            sandbox: b"c",
            ..original
        },
        PlanOrigin {
            home: None,
            ..original
        },
        PlanOrigin {
            home: Some(b"c"),
            ..original
        },
        PlanOrigin {
            generation: 6,
            ..original
        },
        PlanOrigin {
            generation: 8,
            ..original
        },
    ] {
        assert!(!seal_plan_origin_matches(original, different));
    }
    let without_home = PlanOrigin {
        home: None,
        ..original
    };
    assert!(seal_plan_origin_matches(without_home, without_home));
}

#[test]
fn plan_preserves_the_three_distinct_roots() {
    let home = [PathPart::Root, PathPart::Normal(b"home")];
    let state = [PathPart::Root, PathPart::Normal(b"state")];
    let transfer = [PathPart::Root, PathPart::Normal(b"transfer")];
    let original = PlanPaths {
        home: &home,
        state: &state,
        transfer: &transfer,
    };
    assert!(seal_plan_paths_match(original, original));
    for different in [
        PlanPaths {
            home: &home[..1],
            ..original
        },
        PlanPaths {
            state: &transfer,
            ..original
        },
        PlanPaths {
            state: &transfer,
            transfer: &state,
            ..original
        },
        PlanPaths {
            transfer: &home,
            ..original
        },
    ] {
        assert!(!seal_plan_paths_match(original, different));
    }
}

#[test]
fn inventory_digest_and_count_must_both_match() {
    assert!(seal_inventory_matches(b"pin", 3, b"pin", 3));
    assert!(!seal_inventory_matches(b"pin", 3, b"wrong", 3));
    assert!(!seal_inventory_matches(b"pin", 3, b"pin", 2));
}

#[test]
fn only_the_two_required_metadata_files_may_follow_records() {
    assert!(seal_directory_count_matches(5, 3));
    assert!(!seal_directory_count_matches(6, 3));
    assert!(!seal_directory_count_matches(4, 3));
    assert!(seal_directory_count_matches(usize::MAX, usize::MAX - 2));
    assert!(!seal_directory_count_matches(usize::MAX, usize::MAX - 1));
}

#[test]
fn plan_precedes_the_seal() {
    assert!(seal_metadata_names_match(b"plan.json", b"sealed.json"));
    assert!(!seal_metadata_names_match(b"sealed.json", b"plan.json"));
    assert!(!seal_metadata_names_match(b"plan.json", b"foreign.json"));
}

#[test]
fn directory_requires_the_effective_owner_and_private_mode() {
    assert!(seal_directory_is_private(7, 7, 0o700));
    assert!(!seal_directory_is_private(7, 7, 0o710));
    assert!(!seal_directory_is_private(8, 7, 0o700));
}

#[test]
fn record_name_matches_the_retained_index_exactly() {
    assert!(seal_record_name_matches(0, b"00000000.record"));
    assert!(seal_record_name_matches(1, b"00000001.record"));
    assert!(seal_record_name_matches(65_535, b"00065535.record"));
    assert!(!seal_record_name_matches(2, b"00000001.record"));
    assert!(!seal_record_name_matches(1, b"0000001.record"));
    assert!(!seal_record_name_matches(1, b"00000001.record.old"));
    assert!(!seal_record_name_matches(1, b"0000000+.record"));
    assert!(!seal_record_name_matches(100_000_000, b"100000000.record"));
}
