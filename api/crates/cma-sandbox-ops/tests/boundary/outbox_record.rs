use cma_sandbox_ops::outbox_record_rules::*;

const OWN: HomeRequestFacts<'static> = HomeRequestFacts {
    valid: true,
    scoped: true,
    native: false,
    sandbox: "sbx_1",
};

#[test]
fn only_the_original_dispatch_of_the_own_sandbox_counts() {
    let original = |request, sandbox, dispatch, generation| {
        original_home_dispatch(request, sandbox, dispatch, (4, "op_1"), generation)
    };
    assert!(original(OWN, "sbx_1", (4, "op_1"), 1));
    assert!(original(OWN, "sbx_1", (3, "op_0"), 1));
    assert!(!original(OWN, "sbx_2", (4, "op_1"), 1));
    assert!(!original(OWN, "sbx_1", (4, "op_0"), 1));
    assert!(!original(OWN, "sbx_1", (5, "op_1"), 1));
    assert!(!original(OWN, "sbx_1", (0, "op_1"), 1));
    assert!(!original(OWN, "sbx_1", (4, "op_1"), 0));
    for broken in [
        HomeRequestFacts {
            valid: false,
            ..OWN
        },
        HomeRequestFacts {
            scoped: false,
            ..OWN
        },
        HomeRequestFacts {
            native: true,
            ..OWN
        },
    ] {
        assert!(!original(broken, "sbx_1", (4, "op_1"), 1));
    }
}

#[test]
fn a_confirmed_home_names_its_recorded_allocation() {
    let native = |valid, member, member_uid| ConfirmedHomeEvidence::Native {
        valid,
        member,
        member_uid,
    };
    let ordinary = |reference, generation| ConfirmedHomeEvidence::Ordinary {
        reference,
        generation,
    };
    let target =
        |evidence| confirmed_home_target("sbx_1", "sbx_1", true, ("home", "uid-1"), evidence);
    assert!(target(native(true, Some("home"), "uid-1")));
    assert!(target(ordinary("home", "uid-1")));
    for other in [
        native(false, Some("home"), "uid-1"),
        native(true, None, "uid-1"),
        native(true, Some("other"), "uid-1"),
        native(true, Some("home"), "uid-2"),
        ordinary("other", "uid-1"),
        ordinary("home", "uid-2"),
    ] {
        assert!(!target(other));
    }
    let allocation = ("home", "uid-1");
    assert!(!confirmed_home_target(
        "sbx_2",
        "sbx_1",
        true,
        allocation,
        ordinary("home", "uid-1")
    ));
    assert!(!confirmed_home_target(
        "sbx_1",
        "sbx_1",
        false,
        allocation,
        ordinary("home", "uid-1")
    ));
}

#[test]
fn a_reservation_belongs_to_its_sandbox() {
    assert!(home_reservation_target("sbx_1", "sbx_1", true, None));
    assert!(home_reservation_target("sbx_1", "sbx_1", true, Some(true)));
    assert!(!home_reservation_target(
        "sbx_1",
        "sbx_1",
        true,
        Some(false)
    ));
    assert!(!home_reservation_target("sbx_1", "sbx_1", false, None));
    assert!(!home_reservation_target("sbx_2", "sbx_1", true, None));
}

#[test]
fn a_reservation_ends_only_by_extending_its_cleanup() {
    assert!(home_reservation_finality("evidence", true, None, true));
    assert!(home_reservation_finality(
        &"e".repeat(256),
        true,
        Some(true),
        true
    ));
    assert!(!home_reservation_finality(
        &"e".repeat(257),
        true,
        Some(true),
        true
    ));
    assert!(!home_reservation_finality("evidence", false, None, true));
    assert!(!home_reservation_finality(
        "evidence",
        true,
        Some(false),
        true
    ));
    assert!(!home_reservation_finality("evidence", true, None, false));
}

#[test]
fn a_home_of_a_group_ends_only_with_its_own_proof() {
    let deleted = |valid, original, operation, receipt_id| HomeProof::Dispatched {
        valid,
        original,
        operation,
        receipt_id,
    };
    let ends = |proof| home_target_finality(true, "evidence", true, "debt_1", proof);
    assert!(ends(HomeProof::Confirmed));
    assert!(ends(HomeProof::Reservation { finished: true }));
    assert!(ends(deleted(true, true, "debt_1", Some("evidence"))));
    for other in [
        HomeProof::Mismatched,
        HomeProof::Reservation { finished: false },
        deleted(false, true, "debt_1", Some("evidence")),
        deleted(true, false, "debt_1", Some("evidence")),
        deleted(true, true, "debt_2", Some("evidence")),
        deleted(true, true, "debt_1", Some("another")),
        deleted(true, true, "debt_1", None),
    ] {
        assert!(!ends(other));
    }
    assert!(!home_target_finality(
        false,
        "evidence",
        true,
        "debt_1",
        HomeProof::Confirmed
    ));
    assert!(!home_target_finality(
        true,
        "evidence",
        false,
        "debt_1",
        HomeProof::Confirmed
    ));
    let long = "e".repeat(257);
    assert!(!home_target_finality(
        true,
        &long,
        true,
        "debt_1",
        HomeProof::Confirmed
    ));
}

#[test]
fn a_mint_guard_stores_only_its_derived_key() {
    assert!(mint_guard_payload(true, 1, "mint_1", "mint_1"));
    assert!(!mint_guard_payload(false, 1, "mint_1", "mint_1"));
    assert!(!mint_guard_payload(true, 2, "mint_1", "mint_1"));
    assert!(!mint_guard_payload(true, 1, "mint_2", "mint_1"));
}

#[test]
fn both_keys_of_a_guard_come_from_its_origin() {
    assert!(mint_guard_identity(
        true,
        ("debt", "debt"),
        ("mint", "mint")
    ));
    assert!(!mint_guard_identity(
        false,
        ("debt", "debt"),
        ("mint", "mint")
    ));
    assert!(!mint_guard_identity(
        true,
        ("other", "debt"),
        ("mint", "mint")
    ));
    assert!(!mint_guard_identity(
        true,
        ("debt", "debt"),
        ("other", "mint")
    ));
}

#[test]
fn a_migrated_home_needs_one_recorded_allocation() {
    assert!(historical_home_recorded(true, false, false));
    assert!(historical_home_recorded(false, true, false));
    assert!(historical_home_recorded(false, false, true));
    assert!(!historical_home_recorded(false, false, false));
}

#[test]
fn a_recorded_generation_starts_at_one() {
    assert!(historical_generation(1));
    assert!(historical_generation(i64::MAX));
    assert!(!historical_generation(0));
    assert!(!historical_generation(-1));
}

#[test]
fn only_an_empty_scope_counts_as_absent() {
    assert!(historical_field_recorded(true, false, false));
    assert!(historical_field_recorded(true, false, true));
    assert!(historical_field_recorded(true, true, false));
    assert!(!historical_field_recorded(true, true, true));
    assert!(!historical_field_recorded(false, false, false));
}

#[test]
fn any_full_evidence_asks_for_the_complete_check() {
    assert!(!historical_home_is_complete(false, false, false, false));
    for place in 0..4 {
        let recorded = |at| at == place;
        assert!(historical_home_is_complete(
            recorded(0),
            recorded(1),
            recorded(2),
            recorded(3)
        ));
    }
}

#[test]
fn only_an_ordinary_bare_receipt_skips_the_check() {
    assert!(reference_only_receipt(false, false, false));
    assert!(!reference_only_receipt(true, false, false));
    assert!(!reference_only_receipt(false, true, false));
    assert!(!reference_only_receipt(false, false, true));
}

#[test]
fn a_recorded_pool_contradicts_nothing() {
    let bare = HistoricalPool {
        home: true,
        policy: true,
        generation: 1,
        cleanup: None,
        claim: None,
        cleanup_claim: None,
        claims_agree: None,
    };
    let yes = Some(true);
    let no = Some(false);
    assert!(historical_pool_identity(bare));
    assert!(historical_pool_identity(HistoricalPool {
        cleanup: yes,
        claim: Some((true, true)),
        cleanup_claim: Some((true, true)),
        claims_agree: yes,
        ..bare
    }));
    for other in [
        HistoricalPool {
            home: false,
            ..bare
        },
        HistoricalPool {
            policy: false,
            ..bare
        },
        HistoricalPool {
            generation: 0,
            ..bare
        },
        HistoricalPool {
            cleanup: no,
            ..bare
        },
        HistoricalPool {
            claim: Some((false, true)),
            ..bare
        },
        HistoricalPool {
            claim: Some((true, false)),
            ..bare
        },
        HistoricalPool {
            cleanup_claim: Some((false, true)),
            ..bare
        },
        HistoricalPool {
            cleanup_claim: Some((true, false)),
            ..bare
        },
        HistoricalPool {
            claims_agree: no,
            ..bare
        },
    ] {
        assert!(!historical_pool_identity(other));
    }
}

#[test]
fn every_recorded_claim_is_the_receipts_claim() {
    assert!(historical_receipt_claims(true, None, None));
    assert!(historical_receipt_claims(true, Some(true), Some(true)));
    assert!(!historical_receipt_claims(false, None, None));
    assert!(!historical_receipt_claims(true, Some(false), None));
    assert!(!historical_receipt_claims(true, None, Some(false)));
}

#[test]
fn a_runtime_keeps_the_requested_generation() {
    assert!(same_generation(3, 3));
    assert!(!same_generation(4, 3));
}

#[test]
fn a_native_origin_needs_all_three_answers() {
    assert!(native_origin_is_valid(true, true, true));
    assert!(!native_origin_is_valid(false, true, true));
    assert!(!native_origin_is_valid(true, false, true));
    assert!(!native_origin_is_valid(true, true, false));
}

#[test]
fn one_malformed_identity_refuses_the_record() {
    assert!(identities_valid(&[]));
    assert!(identities_valid(&["sbx_1", "owner"]));
    for malformed in ["", " ", "a\u{7f}"] {
        assert!(!identities_valid(&[malformed]));
        assert!(!identities_valid(&["sbx_1", malformed]));
        assert!(!identities_valid(&[malformed, "sbx_1"]));
    }
}

#[test]
fn a_group_needs_one_final_proof_for_each_home() {
    assert!(home_group_finality(1, &[true]));
    assert!(home_group_finality(2, &[true, true]));
    assert!(!home_group_finality(0, &[]));
    assert!(!home_group_finality(1, &[]));
    assert!(!home_group_finality(2, &[true]));
    assert!(!home_group_finality(1, &[true, true]));
    assert!(!home_group_finality(2, &[true, false]));
    assert!(!home_group_finality(2, &[false, true]));
}

#[test]
fn an_absent_comparison_refuses_nothing() {
    assert!(not_refused(None));
    assert!(not_refused(Some(true)));
    assert!(!not_refused(Some(false)));
}
