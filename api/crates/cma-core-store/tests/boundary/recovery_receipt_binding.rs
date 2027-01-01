use cma_core_store::agent_capacity_recovery::{
    current_result::ResultPosition,
    receipt_binding::{recovery_receipt_lineage_matches, recovery_receipt_source_matches},
    result_rules::RecoveryPublication,
};

#[test]
fn source_requires_the_original_incarnation_and_step() {
    let incarnation = "incarnation";
    let key = "recovery:step:2";
    assert!(recovery_receipt_source_matches(
        incarnation,
        key,
        incarnation,
        key
    ));
    assert!(!recovery_receipt_source_matches(
        "foreign",
        key,
        incarnation,
        key
    ));
    assert!(!recovery_receipt_source_matches(
        incarnation,
        "recovery",
        incarnation,
        key
    ));
}

#[test]
fn admission_and_latest_receipts_bind_the_recovery_position() {
    let admitted = RecoveryPublication {
        expected_revision: 11,
        result_revision: 12,
        expected_seq: 40,
        last_seq: 40,
        appended_at: "admitted",
    };
    let latest = RecoveryPublication {
        expected_revision: 12,
        result_revision: 13,
        expected_seq: 40,
        last_seq: 41,
        appended_at: "completed",
    };
    let retained = ResultPosition {
        revision: 13,
        sequence: 41,
    };
    let current = ResultPosition {
        revision: 13,
        sequence: 42,
    };
    assert!(recovery_receipt_lineage_matches(
        admitted, latest, 40, retained, current
    ));
    assert!(!recovery_receipt_lineage_matches(
        admitted, latest, 41, retained, current
    ));
    for wrong_admission in [
        RecoveryPublication {
            expected_seq: 39,
            ..admitted
        },
        RecoveryPublication {
            expected_revision: 10,
            ..admitted
        },
        RecoveryPublication {
            expected_revision: i64::MAX,
            ..admitted
        },
        RecoveryPublication {
            expected_seq: -1,
            last_seq: -1,
            ..admitted
        },
    ] {
        assert!(!recovery_receipt_lineage_matches(
            wrong_admission,
            latest,
            40,
            retained,
            current
        ));
    }
    for wrong_latest in [
        RecoveryPublication {
            result_revision: 11,
            ..latest
        },
        RecoveryPublication {
            last_seq: 39,
            ..latest
        },
    ] {
        assert!(!recovery_receipt_lineage_matches(
            admitted,
            wrong_latest,
            40,
            retained,
            current
        ));
    }
    for behind in [
        ResultPosition {
            revision: 12,
            ..current
        },
        ResultPosition {
            sequence: 40,
            ..current
        },
    ] {
        assert!(!recovery_receipt_lineage_matches(
            admitted, latest, 40, retained, behind
        ));
    }
}
