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

#[test]
fn a_stored_result_needs_both_digests_its_bounds_and_its_times() {
    let whole = RetainedDigest {
        generic: true,
        bytes: &[7; 32],
    };
    let short = RetainedDigest {
        bytes: &[7; 31],
        ..whole
    };
    let other_type = RetainedDigest {
        generic: false,
        ..whole
    };
    let completed = Some(FACTS.published_at);
    let accepted = |agent, logs, failure, time: Option<u64>, completed_at| {
        recovery_result_accepted(
            agent,
            logs,
            FACTS,
            failure,
            || time,
            ResultPhase::Completed,
            completed_at,
        )
    };
    assert!(accepted(whole, whole, 39, Some(1), completed));
    for (agent, logs) in [
        (short, whole),
        (whole, short),
        (other_type, whole),
        (whole, other_type),
    ] {
        assert!(!accepted(agent, logs, 39, Some(1), completed));
    }
    assert!(!accepted(whole, whole, 41, Some(1), completed));
    assert!(!accepted(whole, whole, 39, None, completed));
    assert!(!accepted(whole, whole, 39, Some(1), None));
    // The time is parsed only inside the bounds.
    assert!(!recovery_result_accepted(
        whole,
        whole,
        FACTS,
        41,
        || -> Option<u64> { panic!("the time is parsed only inside the bounds") },
        ResultPhase::Completed,
        completed,
    ));
}

#[test]
fn a_publication_needs_the_same_digest_and_the_same_coordinates() {
    let publication = RecoveryPublication {
        expected_revision: 11,
        result_revision: 12,
        expected_seq: 39,
        last_seq: 40,
        appended_at: "2026-11-11T00:00:00Z",
    };
    let accepted = |stored: &u8, phase| {
        recovery_publication_accepted(
            stored,
            &4,
            |left, right| left == right,
            FACTS,
            publication,
            phase,
        )
    };
    assert!(accepted(&4, ResultPhase::Completed));
    assert!(!accepted(&5, ResultPhase::Completed));
    assert!(!accepted(&4, ResultPhase::Admitted));
}
