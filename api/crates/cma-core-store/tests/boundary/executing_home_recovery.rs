use cma_core_store::sandbox_storage::executing_home_recovery::rules::{
    claim_guard_matches, ClaimGuardIdentity,
};

#[test]
fn create_claim_guard_requires_original_identity() {
    let observed = || ClaimGuardIdentity {
        operation_id: "provision:test",
        origin_fence: 4,
        runtime_generation: 7,
        claim_key: "original-claim",
    };
    assert!(claim_guard_matches(observed(), observed()));
    for foreign in [
        ClaimGuardIdentity {
            operation_id: "other-create",
            ..observed()
        },
        ClaimGuardIdentity {
            origin_fence: 6,
            ..observed()
        },
        ClaimGuardIdentity {
            runtime_generation: 8,
            ..observed()
        },
        ClaimGuardIdentity {
            claim_key: "other-claim",
            ..observed()
        },
    ] {
        assert!(!claim_guard_matches(foreign, observed()));
    }
}

#[test]
fn only_executing_provision_recovers_the_initial_home() {
    use cma_core_store::sandbox_storage::executing_home_recovery::rules::{
        initial_home_read, RecoveryOperation, RecoveryPhase,
    };
    assert!(initial_home_read(
        RecoveryOperation::Provision,
        RecoveryPhase::Executing
    ));
    assert!(!initial_home_read(
        RecoveryOperation::Provision,
        RecoveryPhase::Other
    ));
    assert!(!initial_home_read(
        RecoveryOperation::Other,
        RecoveryPhase::Executing
    ));
}

#[test]
fn retained_detached_record_wins_before_any_pool_decode() {
    use cma_core_store::sandbox_storage::executing_home_recovery::rules::{
        select_home_record, HomeRecord,
    };
    assert!(matches!(
        select_home_record(Some(&17), Some(&29)),
        HomeRecord::Detached(&17)
    ));
    assert!(matches!(
        select_home_record(None, Some(&29)),
        HomeRecord::Guard(&29)
    ));
    assert!(matches!(
        select_home_record::<i32>(None, None),
        HomeRecord::Missing
    ));
}

#[test]
fn pool_recovery_returns_the_exact_guarded_pool() {
    use cma_core_store::sandbox_storage::executing_home_recovery::rules::recover_guarded_pool;
    assert_eq!(
        recover_guarded_pool(true, "pool-original"),
        Some("pool-original")
    );
    assert_eq!(recover_guarded_pool(false, "pool-original"), None);
}

#[test]
fn recovery_admission_requires_the_exact_generation_successor() {
    use cma_core_store::sandbox_storage::executing_home_recovery::rules::next_recovery_admission_generation;

    assert_eq!(next_recovery_admission_generation(0), Some(1));
    assert_eq!(
        next_recovery_admission_generation(u64::MAX - 1),
        Some(u64::MAX)
    );
    assert_eq!(next_recovery_admission_generation(u64::MAX), None);
}

#[test]
fn recovery_evidence_requires_the_exact_captured_agent() {
    use cma_core_store::sandbox_storage::executing_home_recovery::rules::{
        recovery_agent_generations, RecoveryAgentConflict,
    };

    let current = ("agent-one", 57);
    assert_eq!(
        recovery_agent_generations(Some((&current, 11, 12)), &current, PartialEq::eq),
        Ok(Some((11, 12)))
    );
    assert_eq!(
        recovery_agent_generations(Some((&("agent-one", 58), 11, 12)), &current, PartialEq::eq),
        Err(RecoveryAgentConflict)
    );
    assert_eq!(
        recovery_agent_generations(None, &current, |_, _| panic!("no captured Agent")),
        Ok(None)
    );
}

#[test]
fn unpublished_recovery_checks_both_original_publication_marks() {
    use cma_core_store::sandbox_storage::executing_home_recovery::rules::{
        recovery_generation_published, recovery_required_generation, MissingRecoveryGeneration,
    };

    assert_eq!(
        recovery_required_generation(true, None),
        Err(MissingRecoveryGeneration)
    );
    assert_eq!(recovery_required_generation(false, None), Ok(None));
    assert_eq!(recovery_required_generation(true, Some(7)), Ok(Some(7)));
    assert!(!recovery_generation_published(true, Some(7), 6, 5));
    assert!(recovery_generation_published(true, Some(7), 7, 5));
    assert!(recovery_generation_published(true, Some(7), 6, 7));
    assert!(!recovery_generation_published(false, Some(7), 8, 9));
    assert!(!recovery_generation_published(
        true,
        None,
        u64::MAX,
        u64::MAX
    ));
}

#[test]
fn legacy_publication_requires_the_exact_event_kind_and_generation() {
    use cma_core_store::sandbox_storage::executing_home_recovery::rules::{
        recovery_legacy_event_published, LegacyPublication,
    };

    assert!(recovery_legacy_event_published(
        Some(7),
        LegacyPublication::Opened(7)
    ));
    assert!(recovery_legacy_event_published(
        Some(7),
        LegacyPublication::Retired(8)
    ));
    assert!(!recovery_legacy_event_published(
        Some(7),
        LegacyPublication::Opened(6)
    ));
    assert!(!recovery_legacy_event_published(
        None,
        LegacyPublication::Retired(u64::MAX)
    ));
    assert!(!recovery_legacy_event_published(
        Some(0),
        LegacyPublication::Other
    ));
}
