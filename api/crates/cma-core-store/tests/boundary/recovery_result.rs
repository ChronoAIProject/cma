use cma_core_store::agent_capacity_recovery::result_rules::*;

const FACTS: RecoveryResultFacts<'_> = RecoveryResultFacts {
    revision: 12,
    through: 40,
    published_at: "2026-11-11T00:00:00Z",
};

#[test]
fn recovery_result_keeps_the_original_creation_and_bounds() {
    let identity = RecoveryIdentity {
        agent: "a",
        key: "k",
        fingerprint: "f",
    };
    assert!(recovery_identity_matches(identity, identity));
    assert!(!recovery_identity_matches(
        RecoveryIdentity {
            agent: "b",
            ..identity
        },
        identity
    ));
    assert!(!recovery_identity_matches(
        RecoveryIdentity {
            key: "new",
            ..identity
        },
        identity
    ));
    assert!(!recovery_identity_matches(
        RecoveryIdentity {
            fingerprint: "other",
            ..identity
        },
        identity
    ));
    assert!(recovery_result_bounds_match(FACTS, 40));
    assert!(!recovery_result_bounds_match(FACTS, 41));
    assert!(!recovery_result_bounds_match(
        RecoveryResultFacts {
            revision: 0,
            ..FACTS
        },
        40,
    ));
    assert!(!recovery_result_bounds_match(
        RecoveryResultFacts {
            revision: i64::MAX as u64 + 1,
            ..FACTS
        },
        40,
    ));
    let at_limit = RecoveryResultFacts {
        revision: i64::MAX as u64,
        through: 9_007_199_254_740_991,
        ..FACTS
    };
    assert!(recovery_result_bounds_match(at_limit, 40));
    assert!(!recovery_result_bounds_match(
        RecoveryResultFacts {
            through: 9_007_199_254_740_992,
            ..at_limit
        },
        40,
    ));
    let multibyte = "é".repeat(33);
    assert!(!recovery_result_bounds_match(
        RecoveryResultFacts {
            published_at: &multibyte,
            ..FACTS
        },
        40,
    ));
}

#[test]
fn recovery_result_requires_the_exact_completion_time() {
    let published_at = FACTS.published_at;
    assert!(recovery_result_completion_matches(
        published_at,
        ResultPhase::Completed,
        Some(published_at),
    ));
    assert!(!recovery_result_completion_matches(
        published_at,
        ResultPhase::Completed,
        None,
    ));
    assert!(!recovery_result_completion_matches(
        published_at,
        ResultPhase::Completed,
        Some("2026-11-11T00:00:01Z"),
    ));
    for phase in [
        ResultPhase::Admitted,
        ResultPhase::Attaching,
        ResultPhase::Superseded,
    ] {
        assert!(recovery_result_completion_matches(
            published_at,
            phase,
            None
        ));
    }
}

#[test]
fn recovery_result_checks_the_exact_immutable_publication() {
    let publication = RecoveryPublication {
        expected_revision: 11,
        result_revision: 12,
        expected_seq: 39,
        last_seq: 40,
        appended_at: "2026-11-11T00:00:00Z",
    };
    assert!(recovery_result_publication_matches(
        FACTS,
        publication,
        ResultPhase::Completed
    ));
    assert!(!recovery_result_publication_matches(
        FACTS,
        publication,
        ResultPhase::Admitted
    ));
    assert!(recovery_result_publication_matches(
        FACTS,
        RecoveryPublication {
            expected_seq: 40,
            ..publication
        },
        ResultPhase::Admitted
    ));
    for wrong in [
        RecoveryPublication {
            expected_seq: 38,
            ..publication
        },
        RecoveryPublication {
            expected_revision: 10,
            ..publication
        },
        RecoveryPublication {
            result_revision: 13,
            ..publication
        },
        RecoveryPublication {
            last_seq: 41,
            ..publication
        },
        RecoveryPublication {
            appended_at: "2026-11-11T00:00:01Z",
            ..publication
        },
    ] {
        assert!(!recovery_result_publication_matches(
            FACTS,
            wrong,
            ResultPhase::Completed
        ));
    }
}

#[test]
fn recovery_result_checks_the_exact_completion_log() {
    let log = RecoveryLog {
        agent: "agent",
        sequence: 40,
        appended_at: "2026-11-11T00:00:00Z",
        from: "failed",
        to: "ready",
    };
    assert!(recovery_result_log_matches(
        FACTS,
        ResultPhase::Admitted,
        "agent",
        None,
        RecoveryLogBatch::Empty
    ));
    assert!(!recovery_result_log_matches(
        FACTS,
        ResultPhase::Completed,
        "agent",
        None,
        RecoveryLogBatch::Empty
    ));
    assert!(!recovery_result_log_matches(
        FACTS,
        ResultPhase::Completed,
        "agent",
        None,
        RecoveryLogBatch::Other
    ));
    assert!(!recovery_result_log_matches(
        FACTS,
        ResultPhase::Admitted,
        "agent",
        None,
        RecoveryLogBatch::OneStatus(log)
    ));
    assert!(recovery_result_log_matches(
        FACTS,
        ResultPhase::Completed,
        "agent",
        None,
        RecoveryLogBatch::OneStatus(log)
    ));
    assert!(!recovery_result_log_matches(
        FACTS,
        ResultPhase::Completed,
        "agent",
        Some(1),
        RecoveryLogBatch::OneStatus(log)
    ));
    for to in ["working", "waiting_approval"] {
        let changed = RecoveryLogBatch::OneStatus(RecoveryLog { to, ..log });
        assert!(recovery_result_log_matches(
            FACTS,
            ResultPhase::Completed,
            "agent",
            Some(1),
            changed
        ));
        assert!(!recovery_result_log_matches(
            FACTS,
            ResultPhase::Completed,
            "agent",
            None,
            changed
        ));
    }
    for wrong in [
        RecoveryLog {
            agent: "other",
            ..log
        },
        RecoveryLog {
            sequence: 41,
            ..log
        },
        RecoveryLog {
            from: "stopped",
            ..log
        },
        RecoveryLog {
            to: "paused",
            ..log
        },
        RecoveryLog {
            appended_at: "2026-11-11T00:00:01Z",
            ..log
        },
    ] {
        assert!(!recovery_result_log_matches(
            FACTS,
            ResultPhase::Completed,
            "agent",
            None,
            RecoveryLogBatch::OneStatus(wrong)
        ));
    }
}

#[test]
fn every_domain_phase_keeps_its_own_tag() {
    use cma_core_store::agent_capacity_recovery::records::result_phase;
    use layer2_core::sandbox::agent_capacity_recovery::state::RecoveryPhase;

    assert!(matches!(
        result_phase(RecoveryPhase::Admitted),
        ResultPhase::Admitted
    ));
    assert!(matches!(
        result_phase(RecoveryPhase::Attaching),
        ResultPhase::Attaching
    ));
    assert!(matches!(
        result_phase(RecoveryPhase::Completed),
        ResultPhase::Completed
    ));
    assert!(matches!(
        result_phase(RecoveryPhase::Superseded),
        ResultPhase::Superseded
    ));
}
