use cma_core_store::agent_capacity_recovery::{
    current_result::ResultPosition,
    receipt_binding::{
        recovery_digest_kept, recovery_receipt_bound, recovery_receipt_lineage_matches,
        recovery_receipt_source_matches, RecoveryBinding,
    },
    result_rules::{RecoveryIdentity, RecoveryPublication},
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

#[test]
fn a_receipt_needs_its_agent_its_step_and_its_position() {
    let agent = RecoveryIdentity {
        agent: "a",
        key: "k",
        fingerprint: "f",
    };
    let position = ResultPosition {
        revision: 13,
        sequence: 41,
    };
    let binding = RecoveryBinding {
        agent,
        request: agent,
        incarnation: ("life", "life"),
        key: ("step", "step"),
        admitted: RecoveryPublication {
            expected_revision: 11,
            result_revision: 12,
            expected_seq: 40,
            last_seq: 40,
            appended_at: "admitted",
        },
        latest: RecoveryPublication {
            expected_revision: 12,
            result_revision: 13,
            expected_seq: 40,
            last_seq: 41,
            appended_at: "completed",
        },
        failure_seq: 40,
        retained: position,
        current: position,
    };
    assert!(recovery_receipt_bound(&binding));
    for changed in [
        RecoveryBinding {
            agent: RecoveryIdentity {
                agent: "b",
                ..agent
            },
            ..binding
        },
        RecoveryBinding {
            incarnation: ("other", "life"),
            ..binding
        },
        RecoveryBinding {
            key: ("step", "other"),
            ..binding
        },
        RecoveryBinding {
            failure_seq: 39,
            ..binding
        },
    ] {
        assert!(!recovery_receipt_bound(&changed));
    }
}

#[test]
fn a_digest_is_asked_for_only_at_the_retained_position() {
    assert_eq!(recovery_digest_kept(true, || Ok::<_, u8>(true)), Ok(true));
    assert_eq!(recovery_digest_kept(true, || Ok::<_, u8>(false)), Ok(false));
    assert_eq!(recovery_digest_kept(true, || Err(3)), Err(3));
    assert_eq!(
        recovery_digest_kept(false, || -> Result<bool, u8> {
            panic!("a later Agent has another digest")
        }),
        Ok(true)
    );
}
