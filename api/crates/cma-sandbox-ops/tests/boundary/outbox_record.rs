use cma_core_store::outbox_debt_state::{DebtClass, DebtPhase};
use cma_sandbox_ops::outbox_record_rules::*;
use cma_sandbox_ops::outbox_retire_plan_rules::RetirementResourceKind;
use cma_sandbox_ops::outbox_row_state_rules::OutboxRowClass;
use cma_sandbox_ops::outbox_shared_values::{debt_resource_text, DebtResource};
use cma_types::{AgentId, CompensationDebtKind, OutboxStatus, SandboxId, WorkspaceId};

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

/// The three resources with one text.
fn resources() -> [DebtResource; 3] {
    [
        DebtResource::Sandbox(SandboxId("one".into())),
        DebtResource::Workspace(WorkspaceId("one".into())),
        DebtResource::Agent(AgentId("one".into())),
    ]
}

#[test]
fn a_mint_guard_stores_only_its_derived_key() {
    let [own, workspace, agent] = resources();
    assert!(mint_guard_payload(&own, 1, "mint_1", "mint_1"));
    assert!(!mint_guard_payload(&workspace, 1, "mint_1", "mint_1"));
    assert!(!mint_guard_payload(&agent, 1, "mint_1", "mint_1"));
    assert!(!mint_guard_payload(&own, 2, "mint_1", "mint_1"));
    assert!(!mint_guard_payload(&own, 1, "mint_2", "mint_1"));
}

#[test]
fn both_keys_of_a_guard_come_from_its_origin() {
    let [own, workspace, agent] = resources();
    let (debt, mint) = (("debt", "debt"), ("mint", "mint"));
    assert!(mint_guard_identity(&own, debt, mint));
    assert!(!mint_guard_identity(&workspace, debt, mint));
    assert!(!mint_guard_identity(&agent, debt, mint));
    assert!(!mint_guard_identity(&own, ("other", "debt"), mint));
    assert!(!mint_guard_identity(&own, debt, ("other", "mint")));
}

#[test]
fn only_a_sandbox_resource_is_a_sandbox() {
    assert_eq!(
        resources().map(|resource| resource_is_sandbox(&resource)),
        [true, false, false]
    );
}

#[test]
fn a_retirement_keeps_the_kind_of_its_resource() {
    assert_eq!(
        resources().map(|resource| retirement_resource_kind(&resource)),
        [
            RetirementResourceKind::Sandbox,
            RetirementResourceKind::Workspace,
            RetirementResourceKind::Agent
        ]
    );
}

#[test]
fn a_stored_resource_is_read_back_under_its_tag() {
    for resource in resources() {
        let (id, tag) = debt_resource_text(&resource);
        assert_eq!(stored_resource(tag, id.to_owned()), Some(resource.clone()));
    }
    for tag in ["", "Sandbox", "home", "sandbox "] {
        assert_eq!(stored_resource(tag, "one".into()), None);
    }
}

#[test]
fn each_debt_kind_is_read_back_from_its_label() {
    for kind in [
        CompensationDebtKind::CredentialRevoke,
        CompensationDebtKind::ChannelUnbind,
        CompensationDebtKind::HomeStorageRelease,
        CompensationDebtKind::PoolClaimCleanup,
    ] {
        assert_eq!(stored_debt_kind(kind.as_str()), Some(kind));
    }
    for text in ["", "credential", "Channel_unbind", "pool_claim_cleanup "] {
        assert_eq!(stored_debt_kind(text), None);
    }
}

#[test]
fn each_status_and_row_class_keeps_its_meaning() {
    for (status, phase) in [
        (OutboxStatus::GuardPending, DebtPhase::GuardPending),
        (OutboxStatus::Pending, DebtPhase::Pending),
        (OutboxStatus::Settled, DebtPhase::Settled),
        (OutboxStatus::DeadLetter, DebtPhase::DeadLetter),
    ] {
        assert_eq!(debt_phase(status), phase);
    }
    for (row, class) in [
        (OutboxRowClass::MintGuard, DebtClass::MintGuard),
        (
            OutboxRowClass::CredentialRevoke,
            DebtClass::CredentialRevoke,
        ),
        (
            OutboxRowClass::PoolClaimCleanup,
            DebtClass::PoolClaimCleanup,
        ),
        (OutboxRowClass::Other, DebtClass::Other),
    ] {
        assert_eq!(debt_class(row), class);
    }
}

#[test]
fn one_of_three_places_is_enough() {
    assert!(!recorded_in_any(false, false, false));
    assert!(recorded_in_any(true, false, false));
    assert!(recorded_in_any(false, true, false));
    assert!(recorded_in_any(false, false, true));
}

#[test]
fn every_copy_of_an_identity_agrees() {
    use RecordedText::{Absent, Damaged, Text};
    let copies = [Absent, Damaged, Text("one"), Text("two"), Text("three")];
    for home in copies {
        for request in copies {
            for receipt in copies {
                // The reading in order: each copy is read, then compared with the last one before it.
                let mut expected = RepeatedIdentity::Agreed;
                let mut known = None;
                for copy in [home, request, receipt] {
                    match copy {
                        Absent => continue,
                        Damaged => expected = RepeatedIdentity::Damaged,
                        Text(text) if known.is_some_and(|known| known != text) => {
                            expected = RepeatedIdentity::Different;
                        }
                        Text(text) => known = Some(text),
                    }
                    if expected != RepeatedIdentity::Agreed {
                        break;
                    }
                }
                let result = repeated_identity(home, request, receipt);
                assert_eq!(result, expected, "{home:?} {request:?} {receipt:?}");
            }
        }
    }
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
