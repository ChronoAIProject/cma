use cma_sandbox_domain::home_backup::{
    HomeBackup, HomeBackupCustody, HomeBackupCut, HomeBackupDeletionMode,
    HomeBackupDeletionObservation, HomeBackupErasure, HomeBackupError,
    HomeBackupFailure, HomeBackupLease, HomeBackupRetention, HomeBackupRetentionClass,
    HomeBackupSource, HomeBackupState, HomeBackupStorage,
};

const NOW: &str = "2026-11-17T00:00:00Z";

fn failed_backup() -> HomeBackup {
    HomeBackup {
        id: "hb-sandbox-fixture-2".into(),
        sandbox_id: "sandbox-fixture".into(),
        epoch: 2,
        source: HomeBackupSource {
            home_source_id: "source-fixture".into(),
            home_identity: "home-fixture".into(),
            runtime_generation: 3,
            runtime_version: "fixture-image".into(),
            boot_id: "fixture-boot".into(),
        },
        cut: HomeBackupCut {
            requested_at: "2026-11-16T00:00:00Z".into(),
            source_creation_time: Some("2026-11-16T00:00:02Z".into()),
            ready_at: None,
        },
        storage: HomeBackupStorage {
            snapshot_name: "capture-fixture".into(),
            snapshot_class: "retain-fixture".into(),
            source_reference: Some("handle-fixture".into()),
            restore_size_bytes: Some(64),
        },
        custody: HomeBackupCustody {
            encryption_key_version_id: Some("key-fixture".into()),
            auth_key_ids: vec!["auth-one".into(), "auth-two".into()],
        },
        retention: HomeBackupRetention {
            class: HomeBackupRetentionClass::Daily,
            expires_at: NOW.into(),
        },
        state: HomeBackupState::Failed,
        restore_pins: 0,
        lease: None,
        next_fence: 5,
        revision: 7,
        failure: Some(HomeBackupFailure::CopyTimedOut),
        erasure: None,
    }
}

fn next_lease() -> HomeBackupLease {
    HomeBackupLease {
        holder: "fixture:00000000-0000-0000-0000-000000000000".into(),
        token: "00000000-0000-0000-0000-000000000001".into(),
        fence: 5,
        expires_at: "2026-11-17T00:01:00Z".into(),
    }
}

#[test]
fn deletion_claim_keeps_the_record_and_advances_both_counters() {
    let record = failed_backup();
    let lease = next_lease();
    let mut expected = record.clone();
    expected.state = HomeBackupState::Expiring;
    expected.next_fence = 6;
    expected.revision = 8;
    expected.lease = Some(lease.clone());

    assert_eq!(
        record.claim_deletion(HomeBackupDeletionMode::Expiry, NOW, lease),
        Ok(expected)
    );
    assert_eq!(record, failed_backup());
}

#[test]
fn deletion_claim_refusal_precedence_and_independent_counter_limits() {
    let record = failed_backup();
    let mut malformed = next_lease();
    malformed.expires_at = "malformed".into();
    malformed.fence += 1;
    assert_eq!(
        record.claim_deletion(HomeBackupDeletionMode::Expiry, NOW, malformed.clone()),
        Err(HomeBackupError::Conflict)
    );
    malformed.fence = record.next_fence;
    assert_eq!(
        record.claim_deletion(HomeBackupDeletionMode::Expiry, NOW, malformed),
        Err(HomeBackupError::Invalid("noncanonical timestamp"))
    );

    let mut invalid_token = next_lease();
    invalid_token.token = "malformed".into();
    assert_eq!(
        record.claim_deletion(HomeBackupDeletionMode::Expiry, NOW, invalid_token),
        Err(HomeBackupError::Invalid("invalid lease token"))
    );

    let mut exhausted_fence = record.clone();
    exhausted_fence.next_fence = i64::MAX as u64;
    let mut matching_lease = next_lease();
    matching_lease.fence = exhausted_fence.next_fence;
    assert_eq!(
        exhausted_fence.claim_deletion(HomeBackupDeletionMode::Expiry, NOW, matching_lease),
        Err(HomeBackupError::Exhausted)
    );

    let mut exhausted_revision = record;
    exhausted_revision.revision = i64::MAX as u64;
    assert_eq!(
        exhausted_revision.claim_deletion(HomeBackupDeletionMode::Expiry, NOW, next_lease()),
        Err(HomeBackupError::Exhausted)
    );
    let mut expired = next_lease();
    expired.expires_at = NOW.into();
    assert_eq!(
        exhausted_revision.claim_deletion(HomeBackupDeletionMode::Expiry, NOW, expired),
        Err(HomeBackupError::Conflict)
    );
}

#[test]
fn deletion_takeover_requires_the_retained_lease_to_expire() {
    let mut record = failed_backup();
    record.state = HomeBackupState::Expiring;
    let mut prior = next_lease();
    prior.fence = record.next_fence - 1;
    record.lease = Some(prior.clone());
    assert_eq!(
        record.claim_deletion(HomeBackupDeletionMode::Erasure, NOW, next_lease()),
        Err(HomeBackupError::Conflict)
    );

    prior.expires_at = NOW.into();
    record.lease = Some(prior);
    let mut expected = record.clone();
    expected.next_fence += 1;
    expected.revision += 1;
    expected.lease = Some(next_lease());
    assert_eq!(
        record.claim_deletion(HomeBackupDeletionMode::Erasure, NOW, next_lease()),
        Ok(expected)
    );
}

#[test]
fn deletion_completion_checks_cutoff_and_keeps_the_record() {
    let claimed = failed_backup()
        .claim_deletion(HomeBackupDeletionMode::Expiry, NOW, next_lease())
        .unwrap();
    let observation = HomeBackupDeletionObservation {
        snapshot_name: "capture-fixture".into(),
        source_reference: Some("handle-fixture".into()),
        absent: true,
        observed_at: NOW.into(),
        receipt: "observer-receipt".into(),
    };
    assert_eq!(
        claimed.complete_deletion(&observation, "2026-11-17T00:01:00Z"),
        Err(HomeBackupError::Conflict)
    );

    let mut expected = claimed.clone();
    expected.state = HomeBackupState::Deleted;
    expected.revision = 9;
    expected.lease = None;
    expected.erasure = Some(HomeBackupErasure {
        erased_at: NOW.into(),
        receipt: "observer-receipt".into(),
    });
    assert_eq!(claimed.complete_deletion(&observation, NOW), Ok(expected));
    assert_eq!(claimed.state, HomeBackupState::Expiring);
    assert_eq!(claimed.revision, 8);
}

#[test]
fn home_backup_scalar_validation_matches_existing_refusals() {
    use cma_sandbox_domain::home_backup::{counter, nonempty, timestamp, validate_lease_fields};

    assert_eq!(nonempty("Å地"), Ok(()));
    assert_eq!(nonempty("name "), Err(HomeBackupError::Invalid("invalid identifier")));
    assert_eq!(nonempty("name\u{85}part"), Err(HomeBackupError::Invalid("invalid identifier")));
    assert_eq!(counter(0), Err(HomeBackupError::Invalid("invalid counter")));
    assert_eq!(counter(i64::MAX as u64), Ok(()));
    assert_eq!(counter(i64::MAX as u64 + 1), Err(HomeBackupError::Invalid("invalid counter")));
    assert_eq!(timestamp("1970-01-01T00:00:10Z"), Ok(10));
    assert_eq!(timestamp("invalid"), Err(HomeBackupError::Invalid("noncanonical timestamp")));
    assert_eq!(validate_lease_fields(0, "invalid"), Err(HomeBackupError::Invalid("invalid counter")));
    assert_eq!(
        validate_lease_fields(1, "invalid"),
        Err(HomeBackupError::Invalid("noncanonical timestamp"))
    );
    assert_eq!(validate_lease_fields(5, NOW), Ok(()));
}

fn active_schedule() -> cma_sandbox_domain::home_backup::HomeBackupSchedule {
    use cma_sandbox_domain::home_backup::{HomeBackupHome, HomeBackupSchedule, HomeBackupScheduleState};

    HomeBackupSchedule {
        id: "schedule".into(),
        home: HomeBackupHome {
            mode: "native".into(),
            home_source_id: "source-fixture".into(),
            home_identity: "home-fixture".into(),
            source_reference: Some("persistent-home".into()),
        },
        state: HomeBackupScheduleState::Active,
        next_due_at: NOW.into(),
        last_ready_at: None,
        last_ready_backup_id: None,
        lease: Some(next_lease()),
        next_fence: 8,
        in_flight: None,
        revision: 4,
    }
}

#[test]
fn home_backup_retirement_uses_the_original_drain_deadline() {
    use cma_sandbox_domain::home_backup::HomeBackupScheduleState;

    let active = active_schedule();
    let mut expected = active.clone();
    expected.state = HomeBackupScheduleState::Retiring;
    expected.next_fence = 9;
    expected.revision = 5;
    let retired = active.retiring().unwrap();
    assert_eq!(retired, expected);
    assert_eq!(retired.retiring(), Ok(expected));
}

#[test]
fn lease_validation_preserves_holder_token_and_fence_priority() {
    let mut stored = failed_backup();
    let mut authority = next_lease();
    authority.holder = "no-delimiter".into();
    authority.token = "not-a-token".into();
    stored.lease = Some(authority.clone());
    assert_eq!(stored.validate(), Err(HomeBackupError::Invalid("invalid lease holder")));

    authority.holder = "deploy:with:bad-attempt".into();
    stored.lease = Some(authority.clone());
    assert_eq!(stored.validate(), Err(HomeBackupError::Invalid("invalid holder attempt")));

    authority.holder = "deploy:with:00000000-0000-0000-0000-000000000001".into();
    stored.lease = Some(authority.clone());
    assert_eq!(stored.validate(), Err(HomeBackupError::Invalid("invalid lease token")));

    authority.token = "00000000-0000-0000-0000-000000000002".into();
    stored.lease = Some(authority);
    assert_eq!(stored.validate(), Err(HomeBackupError::Invalid("lease exceeds fence high water")));
    stored.next_fence += 1;
    assert_eq!(stored.validate(), Ok(()));
}

#[test]
fn a_checked_result_must_belong_to_its_record() {
    use cma_sandbox_domain::home_backup::{
        check_backup_authority, check_backup_orphan, HomeBackupOrphanObservation,
    };

    let refused = Err(HomeBackupError::Invalid("lease check does not match the stored lease"));
    let malformed = || Some(Err(HomeBackupError::Invalid("invalid lease token")));
    let lease = Some(next_lease());
    assert_eq!(check_backup_authority(&lease, 6, Some(Ok(()))), Ok(()));
    assert_eq!(check_backup_authority(&None, 6, None), Ok(()));
    assert_eq!(check_backup_authority(&lease, 6, None), refused);
    assert_eq!(check_backup_authority(&None, 6, Some(Ok(()))), refused);
    // The result of the lease check comes before the comparison with the high water.
    assert_eq!(
        check_backup_authority(&lease, 5, malformed()),
        Err(HomeBackupError::Invalid("invalid lease token"))
    );

    let mut schedule = active_schedule();
    schedule.lease = lease;
    schedule.next_fence = 6;
    assert_eq!(schedule.validate_checked_schedule(Some(Ok(()))), Ok(()));
    assert_eq!(schedule.validate_checked_schedule(None), refused);
    schedule.revision = 0;
    assert_eq!(
        schedule.validate_checked_schedule(malformed()),
        Err(HomeBackupError::Invalid("invalid counter"))
    );

    let known = failed_backup();
    let observed = HomeBackupOrphanObservation {
        backup_id: known.id.clone(),
        sandbox_id: known.sandbox_id.clone(),
        home_source_id: known.source.home_source_id.clone(),
        home_identity: known.source.home_identity.clone(),
        snapshot_name: known.storage.snapshot_name.clone(),
        snapshot_class: known.storage.snapshot_class.clone(),
        snapshot_generation: "generation".into(),
        source_reference: None,
        creation_time: None,
        ready: false,
    };
    let unpaired = Err(HomeBackupError::Invalid("backup check does not match the catalogued backup"));
    assert_eq!(check_backup_orphan(&observed, Some(&known), None, false, NOW), unpaired);
    assert_eq!(check_backup_orphan(&observed, None, Some(Ok(())), false, NOW), unpaired);
    assert_eq!(
        check_backup_orphan(&observed, Some(&known), malformed(), false, "malformed"),
        Err(HomeBackupError::Invalid("noncanonical timestamp"))
    );
}

#[test]
fn home_backup_claim_keeps_both_successors_and_the_actual_lease() {
    let mut current = active_schedule();
    current.lease = None;
    current.next_fence = 5;
    current.revision = 9;
    let lease = next_lease();
    let mut expected = current.clone();
    expected.next_fence = 6;
    expected.revision = 10;
    expected.lease = Some(lease.clone());

    assert_eq!(current.claim(NOW, lease), Ok(()));
    assert_eq!(current, expected);
    let mut malformed = next_lease();
    malformed.token = "malformed".into();
    assert_eq!(current.claim(NOW, malformed), Err(HomeBackupError::Conflict));
    assert_eq!(current, expected);
}

#[test]
fn orphan_authority_keeps_exact_catalogue_linkage() {
    use cma_sandbox_domain::home_backup::{
        decide_orphan, orphan_optional_identity_differs, HomeBackupOrphanDecision,
        HomeBackupOrphanObservation,
    };

    let known = failed_backup();
    let mut observed = HomeBackupOrphanObservation {
        backup_id: known.id.clone(),
        sandbox_id: known.sandbox_id.clone(),
        home_source_id: known.source.home_source_id.clone(),
        home_identity: known.source.home_identity.clone(),
        snapshot_name: known.storage.snapshot_name.clone(),
        snapshot_class: known.storage.snapshot_class.clone(),
        snapshot_generation: "generation".into(),
        source_reference: None,
        creation_time: None,
        ready: false,
    };
    assert_eq!(decide_orphan(&observed, None, true, NOW), Ok(HomeBackupOrphanDecision::AdmitDeletion));
    assert_eq!(decide_orphan(&observed, Some(&known), false, NOW), Ok(HomeBackupOrphanDecision::Catalogued));
    observed.home_identity.push_str("-other");
    assert_eq!(decide_orphan(&observed, Some(&known), true, NOW), Err(HomeBackupError::Conflict));
    assert_eq!(observed.validate("malformed"), Err(HomeBackupError::Invalid("noncanonical timestamp")));
    assert!(!orphan_optional_identity_differs(&Some("retained".into()), &None));
    assert!(orphan_optional_identity_differs(&Some("retained".into()), &Some("other".into())));
}

#[test]
fn schedule_validation_keeps_exact_authority_and_error_order() {
    use cma_sandbox_domain::home_backup::HomeBackupScheduleState;

    let mut schedule = active_schedule();
    schedule.state = HomeBackupScheduleState::Closed;
    schedule.lease.as_mut().unwrap().token = "malformed".into();
    schedule.last_ready_backup_id = Some("last".into());
    assert_eq!(schedule.validate(), Err(HomeBackupError::Invalid("incomplete latest ready point")));

    schedule.last_ready_backup_id = None;
    assert_eq!(schedule.validate(), Err(HomeBackupError::Invalid("invalid lease token")));

    schedule.lease.as_mut().unwrap().token = next_lease().token;
    assert_eq!(schedule.validate(), Err(HomeBackupError::Invalid("closed schedule retains capture authority")));

    schedule.lease = None;
    assert_eq!(schedule.validate(), Ok(()));
}

#[test]
fn backup_state_validation_keeps_first_evidence_refusal() {
    let mut backup = failed_backup();
    backup.restore_pins = 1;
    backup.failure = None;
    assert_eq!(backup.validate(), Err(HomeBackupError::Invalid("failure state and reason disagree")));
    backup.failure = Some(HomeBackupFailure::CopyTimedOut);
    assert_eq!(backup.validate(), Err(HomeBackupError::Invalid("unavailable backup retains restore pins")));
    backup.restore_pins = 0;
    backup.state = HomeBackupState::Deleted;
    assert_eq!(backup.validate(), Err(HomeBackupError::Invalid("erasure receipt and state disagree")));
}

#[test]
fn backup_capture_history_checks_exact_start_and_ready_bounds() {
    let mut record = failed_backup();
    record.cut.source_creation_time = Some(record.cut.requested_at.clone());
    assert_eq!(record.validate_capture_history(), Ok(()));
    record.cut.source_creation_time = Some("2026-11-15T23:59:59Z".into());
    assert_eq!(record.validate_capture_history(), Err(HomeBackupError::Invalid("capture predates request")));

    record.cut.source_creation_time = None;
    record.cut.ready_at = Some("2026-11-16T00:00:03Z".into());
    assert_eq!(record.validate_capture_history(), Err(HomeBackupError::Invalid("ready point lacks capture time")));
}

#[test]
fn backup_record_fields_keep_their_refusal_order() {
    let refusal = |change: fn(&mut HomeBackup)| {
        let mut record = failed_backup();
        change(&mut record);
        record.validate()
    };
    let invalid = |reason| Err(HomeBackupError::Invalid(reason));
    assert_eq!(refusal(|_| ()), Ok(()));
    assert_eq!(refusal(|r| { r.id = "hb-sandbox-fixture-3".into(); r.source.boot_id.clear(); }), invalid("non-deterministic backup identity"));
    assert_eq!(refusal(|r| { r.epoch = 0; r.id.clear(); }), invalid("invalid counter"));
    assert_eq!(refusal(|r| { r.source.boot_id.clear(); r.revision = 0; }), invalid("invalid identifier"));
    assert_eq!(refusal(|r| { r.revision = 0; r.storage.snapshot_name.clear(); }), invalid("invalid counter"));
    assert_eq!(refusal(|r| { r.custody.auth_key_ids = vec!["same".into(), "same".into()]; r.storage.restore_size_bytes = Some(0); }), invalid("duplicate custody key identity"));
    assert_eq!(refusal(|r| { r.custody.auth_key_ids = vec!["same".into(), "same".into(), " ".into()]; }), invalid("invalid identifier"));
    assert_eq!(refusal(|r| { r.storage.restore_size_bytes = Some(0); r.cut.requested_at.clear(); }), invalid("empty restore size"));
    assert_eq!(refusal(|r| { r.storage.source_reference = Some(String::new()); r.custody.auth_key_ids.clear(); }), invalid("invalid identifier"));
}

#[test]
fn a_stored_time_is_read_like_a_public_one() {
    use cma_sandbox_domain::home_backup::{stored_timestamp, timestamp};

    for text in [NOW, "1970-01-01T00:00:10Z", "invalid", "", "2026-11-17T00:00:00+00:00"] {
        assert_eq!(stored_timestamp(text), timestamp(text), "{text}");
    }
    assert_eq!(stored_timestamp("1970-01-01T00:00:10Z"), Ok(10));
    assert_eq!(
        stored_timestamp("invalid"),
        Err(HomeBackupError::Invalid("noncanonical timestamp"))
    );
}
