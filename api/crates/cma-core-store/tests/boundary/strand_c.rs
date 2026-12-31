use cma_core_store::{
    creation_evidence::{
        linked_pending, permits_created, unlinked_pending, valid_sandbox_id, PendingEvidence,
    },
    outbox_debt_state::{
        counters_exhausted, permits_resolution, permits_settlement, DebtClass, DebtPhase,
        DebtState, GuardResolution, RetireLink,
    },
};
use mongodb::bson::{doc, serialize_to_document};

#[test]
fn debt_counters_and_settlement_phase() {
    let limit = 9_223_372_036_854_775_807;
    assert!(counters_exhausted(limit, None));
    assert!(counters_exhausted(0, Some(limit)));
    assert!(!counters_exhausted(limit - 1, Some(limit - 1)));
    assert!(!counters_exhausted(u64::MAX, Some(u64::MAX)));

    for phase in [
        DebtPhase::GuardPending,
        DebtPhase::Pending,
        DebtPhase::DeadLetter,
    ] {
        assert!(permits_settlement(phase, false));
        assert!(!permits_settlement(phase, true));
    }
    assert!(permits_settlement(DebtPhase::Settled, true));
}

#[test]
fn debt_phases_require_their_own_evidence() {
    let pool = DebtState {
        class: DebtClass::PoolClaimCleanup,
        phase: DebtPhase::Settled,
        resolution: None,
        sandbox_origin: true,
        has_source_guard: false,
        has_reservation: false,
        has_successor: false,
        has_settlement: true,
    };
    assert!(!permits_resolution(DebtState {
        has_settlement: false,
        ..pool
    }));
    assert!(!permits_resolution(DebtState {
        sandbox_origin: false,
        ..pool
    }));
    assert!(permits_resolution(pool));

    let rollback = GuardResolution::RollbackActivated;
    let guard = DebtState {
        class: DebtClass::MintGuard,
        phase: DebtPhase::DeadLetter,
        resolution: Some(&rollback),
        sandbox_origin: true,
        has_source_guard: false,
        has_reservation: true,
        has_successor: false,
        has_settlement: false,
    };
    assert!(!permits_resolution(DebtState {
        has_reservation: false,
        ..guard
    }));
    assert!(!permits_resolution(DebtState {
        has_successor: true,
        ..guard
    }));
    assert!(permits_resolution(guard));

    let release = GuardResolution::TransferredTo {
        retirement: RetireLink {
            op_id: "retire".into(),
            fence: 42,
        },
        successor_key: "debt".into(),
    };
    assert_eq!(
        serialize_to_document(&release).unwrap(),
        doc! {
            "kind": "transferred_to",
            "retirement": { "op_id": "retire", "fence": 42_i64 },
            "successor_key": "debt",
        }
    );
}

#[test]
fn creation_evidence_requires_exact_id_and_linkage() {
    assert!(valid_sandbox_id(&format!("sbx_{}", "a".repeat(64))));
    assert!(!valid_sandbox_id(&format!("sbx_{}", "a".repeat(65))));
    assert!(valid_sandbox_id("sbx_A0-z_"));
    for invalid in ["", "sbx_", "SBX_a", "sbx_é", "sbx_a/b", "sbx_a\n"] {
        assert!(!valid_sandbox_id(invalid));
        assert!(!permits_created(invalid, true, true));
    }
    assert!(permits_created("sbx_a", true, false));
    assert!(permits_created("sbx_a", false, true));
    assert!(!permits_created("sbx_a", false, false));
}

#[test]
fn pending_evidence_uses_the_stored_status_or_live_lease() {
    for status in ["queued", "running", "ready", "waiting_for_connection"] {
        assert_eq!(linked_pending(status), PendingEvidence::InProgress);
    }
    assert_eq!(linked_pending("failed"), PendingEvidence::RecoveryRequired);
    for status in ["settled", "Queued", "unknown", ""] {
        assert_eq!(
            linked_pending(status),
            PendingEvidence::InvalidOperationStatus
        );
    }
    assert!(unlinked_pending(12, 11));
    assert!(!unlinked_pending(12, 12));
    assert!(!unlinked_pending(i64::MIN, i64::MAX));
}

#[test]
fn durable_creation_lookup_requires_its_exact_operation() {
    use cma_core_store::creation_evidence::lookup_matches_record;

    assert!(lookup_matches_record(None, None, None));
    assert!(lookup_matches_record(None, None, Some("operation-a")));
    assert!(lookup_matches_record(
        None,
        Some("operation-a"),
        Some("operation-a"),
    ));
    assert!(!lookup_matches_record(
        None,
        Some("operation-a"),
        Some("operation-b"),
    ));
    assert!(!lookup_matches_record(None, Some("operation-a"), None));
    assert!(!lookup_matches_record(
        Some(""),
        Some("operation-a"),
        Some("operation-a"),
    ));
}

#[test]
fn retained_creation_identifiers_match_exactly_when_supplied() {
    use cma_core_store::creation_evidence::requested_identifier_matches;

    assert!(requested_identifier_matches(None, Some("generation")));
    assert!(requested_identifier_matches(None, None));
    assert!(requested_identifier_matches(
        Some("generation"),
        Some("generation"),
    ));
    assert!(!requested_identifier_matches(Some("generation"), None));
    assert!(!requested_identifier_matches(
        Some("gen"),
        Some("generation"),
    ));
    assert!(!requested_identifier_matches(
        Some("generation-a"),
        Some("generation-b"),
    ));
}

#[test]
fn missing_creation_evidence_uses_unscoped_coverage_only() {
    use cma_core_store::creation_evidence::lookup_allows_coverage;

    assert!(lookup_allows_coverage(None, None));
    assert!(!lookup_allows_coverage(Some(""), None));
    assert!(!lookup_allows_coverage(None, Some("operation-a")));
    assert!(!lookup_allows_coverage(
        Some("claim-a"),
        Some("operation-a")
    ));
}

#[test]
fn retained_creation_requires_the_exact_sandbox_origin() {
    use cma_core_store::creation_evidence::{legacy_creation_sandbox, RetainedCreationOrigin};

    let resolve = |sandbox_id, owner, kind, operation, saved| {
        legacy_creation_sandbox(
            "owner-a",
            "operation-b",
            RetainedCreationOrigin {
                sandbox_id,
                owner,
                kind,
                operation,
            },
            saved,
        )
    };
    assert_eq!(
        resolve("sbx_a", "owner-a", "lifecycle", "operation-b", None),
        Some("sbx_a")
    );
    assert_eq!(
        resolve(
            "sbx_a",
            "owner-a",
            "lifecycle",
            "operation-b",
            Some("sbx_a")
        ),
        Some("sbx_a")
    );
    for (sandbox_id, owner, kind, operation, saved) in [
        ("invalid", "owner-a", "lifecycle", "operation-b", None),
        ("sbx_a", "owner-b", "lifecycle", "operation-b", None),
        ("sbx_a", "owner-a", "trigger", "operation-b", None),
        ("sbx_a", "owner-a", "lifecycle", "operation-a", None),
        (
            "sbx_a",
            "owner-a",
            "lifecycle",
            "operation-b",
            Some("sbx_b"),
        ),
    ] {
        assert_eq!(resolve(sandbox_id, owner, kind, operation, saved), None);
    }
}

#[test]
fn creation_day_coverage_refuses_the_erasure_day() {
    use cma_core_store::creation_evidence::retained_owner_day_coverage;

    assert_eq!(
        retained_owner_day_coverage(2, None, || panic!("missing status reads time")),
        None
    );
    assert_eq!(
        retained_owner_day_coverage(2, Some("requested"), || panic!("pending row reads time")),
        Some(false)
    );
    assert_eq!(
        retained_owner_day_coverage(2, Some("completed"), || None),
        None
    );
    for (day, seconds, covered) in [
        (0, 0, false),
        (1, 86_399, true),
        (1, 86_400, false),
        (1, 172_799, false),
        (2, 172_799, true),
        (213_503_982_334_601, u64::MAX, false),
        (213_503_982_334_602, u64::MAX, true),
    ] {
        assert_eq!(
            retained_owner_day_coverage(day, Some("completed"), || Some(seconds)),
            Some(covered)
        );
    }
}

#[test]
fn retained_creation_receipt_caps_the_original_bytes() {
    use cma_core_store::creation_evidence::{legacy_receipt_bytes, RetainedReceipt};

    assert_eq!(legacy_receipt_bytes(RetainedReceipt::Absent), Some(None));
    assert_eq!(legacy_receipt_bytes(RetainedReceipt::Invalid), None);
    assert_eq!(
        legacy_receipt_bytes(RetainedReceipt::Generic(&[])),
        Some(Some(&[][..]))
    );
    let mut bytes = vec![7; 65_536];
    assert_eq!(
        legacy_receipt_bytes(RetainedReceipt::Generic(&bytes)),
        Some(Some(bytes.as_slice()))
    );
    bytes.push(11);
    assert_eq!(legacy_receipt_bytes(RetainedReceipt::Generic(&bytes)), None);
}

#[test]
fn creation_claim_read_respects_expiry_and_binary_retention() {
    use cma_core_store::creation_evidence::legacy_claim_visible;

    assert_eq!(legacy_claim_visible(Some(true), None, None), Some(false));
    assert_eq!(legacy_claim_visible(None, Some("missing"), None), None);
    assert_eq!(legacy_claim_visible(Some(false), None, None), None);
    for tag in ["null", "missing"] {
        assert_eq!(
            legacy_claim_visible(Some(false), Some(tag), None),
            Some(true)
        );
    }
    assert_eq!(
        legacy_claim_visible(Some(false), Some("binData"), Some(true)),
        Some(true)
    );
    for retained in [Some(false), None] {
        assert_eq!(
            legacy_claim_visible(Some(false), Some("binData"), retained),
            None
        );
    }
    assert_eq!(
        legacy_claim_visible(Some(false), Some("string"), Some(true)),
        None
    );
}

#[test]
fn retained_creation_requires_absent_targets() {
    use cma_core_store::creation_evidence::has_no_existing_target;

    assert!(has_no_existing_target(false, false));
    assert!(!has_no_existing_target(true, false));
    assert!(!has_no_existing_target(false, true));
    assert!(!has_no_existing_target(true, true));
}

#[test]
fn retained_creation_absence_preserves_live_or_recovery() {
    use cma_core_store::creation_evidence::legacy_origin_absence;

    assert_eq!(
        legacy_origin_absence(Some("sbx_a"), || panic!("saved Sandbox reads status")),
        Some(false)
    );
    assert_eq!(legacy_origin_absence(None, || None), None);
    for status in ["queued", "running", "ready", "waiting_for_connection"] {
        assert_eq!(legacy_origin_absence(None, || Some(status)), Some(true));
    }
    for status in ["failed", "settled", "Ready", ""] {
        assert_eq!(legacy_origin_absence(None, || Some(status)), Some(false));
    }
}

#[test]
fn retained_creation_wire_preserves_refusal_precedence() {
    use cma_core_store::creation_evidence::{
        legacy_wire_evidence, LegacyWireEnvelope, LegacyWireEvidence,
    };

    let check = |envelope, uses_wire| {
        legacy_wire_evidence(envelope, uses_wire, "deployment-a", "request-a", |record| {
            record
        })
    };
    use LegacyWireEnvelope::{Malformed, Missing, Present};
    assert!(matches!(
        check(Missing, true),
        LegacyWireEvidence::Unavailable
    ));
    assert!(matches!(
        check(Malformed, false),
        LegacyWireEvidence::Malformed
    ));
    assert!(matches!(
        check(Present((None, None)), false),
        LegacyWireEvidence::Unavailable
    ));
    assert!(matches!(
        check(Present((None, Some("request-b"))), true),
        LegacyWireEvidence::Malformed
    ));
    assert!(matches!(
        check(Present((Some("deployment-b"), None)), true),
        LegacyWireEvidence::Conflict
    ));
    assert!(matches!(
        check(Present((Some("deployment-a"), None)), true),
        LegacyWireEvidence::Malformed
    ));
    assert!(matches!(
        check(Present((Some("deployment-a"), Some("request-b"))), true),
        LegacyWireEvidence::Conflict
    ));
    assert!(matches!(
        check(Present((Some("deployment-a"), Some("request-a"))), true),
        LegacyWireEvidence::Exact
    ));
}

#[test]
fn retained_creation_lookup_keeps_exact_subject_and_request_key() {
    use cma_core_store::creation_evidence::{legacy_bootstrap_lookup, legacy_claim_lookup};

    let claim = legacy_claim_lookup("owner-a", "key-b");
    assert_eq!(claim.compound_id, "_id");
    assert_eq!(claim.subject, ("subject", "owner-a"));
    assert_eq!(claim.operation, ("operation", "sandbox:create"));
    assert_eq!(claim.key, ("key", "key-b"));

    let bootstrap = legacy_bootstrap_lookup("owner-a", "key-b");
    assert_eq!(bootstrap.owner, ("owner", "owner-a"));
    assert_eq!(bootstrap.key, ("key", "key-b"));
}

#[test]
fn retained_creation_origin_lookup_uses_exact_owner_and_operation() {
    use cma_core_store::creation_evidence::legacy_origin_lookup;

    let origin = legacy_origin_lookup("owner-a", "operation-b");
    assert_eq!(origin.owner, ("owner", "owner-a"));
    assert_eq!(origin.kind, ("origin_type", "lifecycle"));
    assert_eq!(origin.operation, ("origin_operation_id", "operation-b"));
    assert_eq!(origin.include, 1);
    assert_eq!(
        origin.projection,
        [
            "_id",
            "document_schema_version",
            "record.owner",
            "record.origin"
        ]
    );
}
