use cma_sandbox_domain::lifecycle_blocker::SandboxLifecycleBlocker;
use cma_sandbox_domain::quota_usage::SandboxQuotaUsage;
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_domain::store::{
    bounded_events, check_record_creation, check_record_save, next_event_sequence, page,
    DesktopSessionRequest, MemoryState, Page, PageRequest, SandboxStoreError,
};
use cma_types::SandboxId;
use serde_json::json;

#[test]
fn sandbox_schedule_reset_and_settlement_preserve_the_record() {
    use cma_sandbox_domain::provision::{RetirementCredentialRecovery, SandboxWorkState};

    let original = SandboxWorkState::settled("before".into());
    assert_eq!(original.ready_at, "before");
    assert_eq!(original.next_fence, 1);
    assert_eq!(original.attempts, 0);
    assert_eq!(original.authority_protocol, None);
    assert_eq!(original.execution, None);
    assert_eq!(original.prepared_installation_digest, None);
    assert_eq!(original.retirement_credential_recovery, None);
    assert_eq!(original.lease, None);

    let mut state = original;
    state.retirement_credential_recovery = Some(RetirementCredentialRecovery {
        newer_than_ms: 8,
        expected_scope: [0; 32],
        previous_token_generation: None,
        authorization_updated: true,
        admitted: None,
    });
    assert_eq!(state.claim("worker".into(), "before", "later".into()), Ok(1));
    state.attempts = 5;
    let mut expected = state.clone();
    expected.attempts = 0;
    expected.lease = None;
    expected.ready_at = "later".into();
    state.reset_schedule("later".into());
    assert_eq!(state, expected);

    assert_eq!(state.claim("worker".into(), "later", "z".into()), Ok(2));
    state.attempts = 3;
    expected.ready_at = "z".into();
    expected.next_fence = 3;
    expected.retirement_credential_recovery = None;
    state.settle("z".into());
    assert_eq!(state, expected);
}

#[test]
fn sandbox_work_claim_preserves_due_boundaries_and_refusal_order() {
    use cma_sandbox_domain::provision::{SandboxWorkLease, SandboxWorkState, RETIREMENT_STOPPED};
    use cma_sandbox_domain::SandboxModelError;

    let mut work = SandboxWorkState::settled(RETIREMENT_STOPPED.into());
    assert!(!work.is_due(RETIREMENT_STOPPED));
    assert!(!work.is_due("z"));

    work.ready_at = "b".into();
    assert!(!work.is_due("a"));
    assert!(work.is_due("b"));
    work.lease = Some(SandboxWorkLease {
        holder: "original".into(),
        fence: 2,
        expires_at: "c".into(),
    });
    assert!(!work.is_due("b"));
    assert!(work.is_due("c"));
    work.next_fence = u64::MAX;
    let prior = work.clone();
    let invalid = Err(SandboxModelError::InvalidValue {
        field: "sandbox.work.lease",
    });
    assert_eq!(work.claim("\u{2003}".into(), "c", "d".into()), invalid);
    assert_eq!(work.claim("worker".into(), "c", "c".into()), invalid);
    assert_eq!(work.claim("worker".into(), "b", "d".into()), invalid);
    assert_eq!(
        work.claim("worker".into(), "c", "d".into()),
        Err(SandboxModelError::InvalidValue {
            field: "sandbox.work.next_fence",
        })
    );
    assert_eq!(work, prior);

    work.next_fence = 3;
    let mut expected = work.clone();
    expected.next_fence = 4;
    expected.lease = Some(SandboxWorkLease {
        holder: " worker ".into(),
        fence: 3,
        expires_at: "d".into(),
    });
    assert_eq!(work.claim(" worker ".into(), "c", "d".into()), Ok(3));
    assert_eq!(work, expected);
}

#[test]
fn sandbox_work_retry_requires_the_exact_owner_and_fence() {
    use cma_sandbox_domain::provision::SandboxWorkState;
    use cma_sandbox_domain::SandboxModelError;

    let mut work = SandboxWorkState::settled("a".into());
    assert_eq!(work.claim("worker".into(), "a", "b".into()), Ok(1));
    work.attempts = u32::MAX;
    let prior = work.clone();
    let stale = Err(SandboxModelError::InvalidValue {
        field: "sandbox.work.fence",
    });
    assert!(!work.owns("other", 1));
    assert!(!work.owns("worker", 2));
    assert!(work.owns("worker", 1));
    assert_eq!(work.retry("other", 1, "c".into()), stale);
    assert_eq!(work.retry("worker", 2, "c".into()), stale);
    assert_eq!(
        work.retry("worker", 1, "c".into()),
        Err(SandboxModelError::InvalidValue {
            field: "sandbox.work.attempts",
        })
    );
    assert_eq!(work, prior);

    work.attempts -= 1;
    let mut expected = work.clone();
    expected.ready_at = "c".into();
    expected.attempts = u32::MAX;
    expected.lease = None;
    assert_eq!(work.retry("worker", 1, "c".into()), Ok(()));
    assert_eq!(work, expected);
    assert!(!work.owns("worker", 1));
}

#[test]
fn work_lease_grants_use_exact_remaining_authority() {
    use cma_sandbox_domain::store::work_lease::{
        rules::checked_work_lease_remaining, WorkLeaseGrant,
    };
    use std::time::Duration;

    let now = "2026-01-01T00:00:00Z";
    let deadline = "2026-01-01T00:00:15Z";
    let conflict = Err(SandboxStoreError::Conflict);
    for millis in [1, 15_000] {
        let grant = WorkLeaseGrant::new(deadline.into(), millis).unwrap();
        assert_eq!(grant.expires_at, deadline);
        assert_eq!(grant.valid_for, Duration::from_millis(millis as u64));
    }
    for millis in [i64::MIN, 0, 15_001, i64::MAX] {
        assert_eq!(WorkLeaseGrant::new(deadline.into(), millis), conflict);
    }
    assert_eq!(WorkLeaseGrant::new("invalid".into(), 1), conflict);
    assert_eq!(
        WorkLeaseGrant::at(deadline.into(), now).unwrap().valid_for,
        Duration::from_secs(15)
    );
    assert_eq!(
        WorkLeaseGrant::at("2026-01-01T00:00:01Z".into(), now)
            .unwrap()
            .valid_for,
        Duration::from_secs(1)
    );
    assert_eq!(
        WorkLeaseGrant::at("2026-01-01T00:00:16Z".into(), now),
        conflict
    );
    assert_eq!(WorkLeaseGrant::at(now.into(), now), conflict);
    assert_eq!(WorkLeaseGrant::at(now.into(), deadline), conflict);
    assert_eq!(WorkLeaseGrant::at(deadline.into(), "invalid"), conflict);
    assert_eq!(WorkLeaseGrant::at("invalid".into(), now), conflict);

    let last_second = (i64::MAX / 1_000) as u64;
    assert_eq!(
        checked_work_lease_remaining(Some(last_second), Some(0)),
        Some((last_second as i64) * 1_000)
    );
    assert_eq!(
        checked_work_lease_remaining(Some(last_second + 1), Some(0)),
        None
    );
    assert_eq!(checked_work_lease_remaining(Some(u64::MAX), Some(0)), None);
}

#[test]
fn work_renewal_keeps_retained_protocol_after_deadline_refusal() {
    use cma_sandbox_domain::provision::SandboxWorkState;
    use cma_sandbox_domain::store::work_lease::{
        renewal_deadline, rules::checked_work_renewal_second, WorkAuthorityProtocol,
    };

    let now = "2026-01-01T00:00:00Z";
    let short = "2026-01-01T00:00:03Z";
    let cap = "2026-01-01T00:00:15Z";
    let long = "2026-01-01T00:00:25Z";
    let conflict = Err(SandboxStoreError::Conflict);
    assert_eq!(renewal_deadline(now, short), Ok(short.into()));
    assert_eq!(renewal_deadline(now, cap), Ok(cap.into()));
    assert_eq!(renewal_deadline(now, long), Ok(cap.into()));
    assert_eq!(renewal_deadline(now, now), conflict);
    assert_eq!(renewal_deadline(short, now), conflict);
    assert_eq!(renewal_deadline(now, "invalid"), conflict);
    assert_eq!(renewal_deadline("0", short), conflict);
    assert_eq!(
        checked_work_renewal_second(b"a", b"b", None, || panic!("request must be parsed first")),
        None
    );
    assert_eq!(
        checked_work_renewal_second(b"a", b"a", Some(1), || panic!("request must be later")),
        None
    );
    assert_eq!(
        checked_work_renewal_second(b"a", b"b", Some(1), || Some(u64::MAX)),
        None
    );

    let mut work = SandboxWorkState::settled(now.into());
    let before = work.clone();
    assert_eq!(
        work.claim_expiry(false, now, "invalid".into()),
        Ok("invalid".into())
    );
    assert_eq!(work, before);
    assert_eq!(work.claim_expiry(true, now, now.into()), conflict);
    let mut renewed = before;
    renewed.authority_protocol = Some(WorkAuthorityProtocol::RenewedV1);
    assert_eq!(work, renewed);
    assert_eq!(work.claim_expiry(false, now, long.into()), Ok(cap.into()));
    assert_eq!(work, renewed);
}

#[test]
fn image_rotation_checks_time_and_version_bytes() {
    use cma_sandbox_domain::store::{validate_image_rotation_request, SandboxImageRotationRequest};
    let mut request = SandboxImageRotationRequest {
        sandbox_id: SandboxId("sandbox".into()),
        requested_at: "2026-01-01T00:00:00Z".into(),
        expected_runtime_version: "é".repeat(256),
    };
    assert_eq!(validate_image_rotation_request(&request), Ok(()));
    let invalid = Err(SandboxStoreError::InvalidTransaction("sandbox maintenance request is invalid"));
    request.expected_runtime_version.push('x');
    assert_eq!(validate_image_rotation_request(&request), invalid);
    request.expected_runtime_version = "\u{2003}".into();
    assert_eq!(validate_image_rotation_request(&request), invalid);
    request.expected_runtime_version = " a ".into();
    assert_eq!(validate_image_rotation_request(&request), Ok(()));
    request.sandbox_id = SandboxId(" \t".into());
    assert_eq!(validate_image_rotation_request(&request), invalid);
    request.sandbox_id = SandboxId("sandbox".into());
    request.requested_at = "invalid".into();
    assert_eq!(validate_image_rotation_request(&request), invalid);
}

#[test]
fn consented_pause_checks_exact_owner_and_log_head() {
    use cma_sandbox_domain::status::AgentStatus;
    use cma_sandbox_domain::store::consented_pause::{
        check_consent_request, consent_activity, consent_header, ConsentActivity, ConsentLog,
    };
    assert_eq!(check_consent_request(Some(1), "a", "a"), Ok(1));
    assert_eq!(
        check_consent_request(None, "a", "b"),
        Err(SandboxStoreError::InvalidTransaction("consented pause time is invalid"))
    );
    assert_eq!(
        check_consent_request(Some(1), "a", "b"),
        Err(SandboxStoreError::InvalidTransaction("consented pause owner differs"))
    );
    assert!(consent_header(SandboxStatus::Active, 1));
    assert!(!consent_header(SandboxStatus::Active, 0));
    assert!(!consent_header(SandboxStatus::Paused, 1));
    let exact_length = "é".repeat(256);
    let too_long = "é".repeat(257);
    let mut row = ConsentActivity {
        agent: "a",
        status: AgentStatus::Ready,
        active_turn: None,
        work_pending: false,
        stop_requested: false,
        queued: false,
        conversation: Some(&exact_length),
        generation: Some(1),
        sequence: 1,
        log: Some(ConsentLog { agent: "a", sequence: 1, appended: Some(10) }),
    };
    assert!(consent_activity(&row, 10));
    assert!(!consent_activity(&row, 9));
    row.status = AgentStatus::Paused;
    row.conversation = Some(" ");
    assert!(consent_activity(&row, 10));
    row.conversation = Some(&too_long);
    assert!(!consent_activity(&row, 10));
    row.conversation = Some("current");
    row.queued = true;
    assert!(!consent_activity(&row, 10));
    row.queued = false;
    row.log.as_mut().unwrap().agent = "b";
    assert!(!consent_activity(&row, 10));
}

#[test]
fn desktop_request_preserves_the_authorized_runtime_binding() {
    let stored = json!({
        "runtime_id": "runtime-1",
        "runtime_version": "v1",
        "bound_at": "2026-01-01T00:00:00Z"
    });
    let legacy: RuntimeBinding = serde_json::from_value(stored.clone()).unwrap();
    assert_eq!(legacy.boot_id, None);
    assert_eq!(legacy.provision_generation, None);
    assert_eq!(serde_json::to_value(&legacy).unwrap(), stored);

    let request = DesktopSessionRequest {
        sandbox_id: SandboxId("sandbox-1".into()),
        session_id: "desktop-2".to_owned(),
        runtime: RuntimeBinding {
            boot_id: Some("boot-3".into()),
            provision_generation: Some(4),
            ..legacy
        },
    };
    let current = json!({
        "boot_id": "boot-3",
        "runtime_id": "runtime-1",
        "runtime_version": "v1",
        "provision_generation": 4,
        "bound_at": "2026-01-01T00:00:00Z"
    });
    assert_eq!(serde_json::to_value(&request.runtime).unwrap(), current);
    assert_eq!(
        serde_json::from_value::<RuntimeBinding>(current.clone()).unwrap(),
        request.runtime
    );
    let mut unknown = current;
    unknown["other"] = json!(true);
    assert!(serde_json::from_value::<RuntimeBinding>(unknown).is_err());
}

#[test]
fn sandbox_page_preserves_opaque_cursors_and_refuses_invalid_limits() {
    assert_eq!(
        PageRequest::default(),
        PageRequest {
            limit: 200,
            cursor: None
        }
    );
    let empty = PageRequest::new(200, Some(String::new())).unwrap();
    assert_eq!(empty.cursor.as_deref(), Some(""));
    for limit in [0, 201, u16::MAX] {
        assert_eq!(
            PageRequest::new(limit, None),
            Err(SandboxStoreError::InvalidPage)
        );
        let invalid = PageRequest {
            limit,
            cursor: None,
        };
        assert_eq!(
            page::<u8>(Vec::new(), &invalid),
            Err(SandboxStoreError::InvalidPage)
        );
    }
    let values = vec![
        ("d".into(), 4),
        ("a".into(), 1),
        ("c".into(), 3),
        ("b".into(), 2),
    ];
    let first = PageRequest::new(2, Some("a".into())).unwrap();
    assert_eq!(
        page(values.clone(), &first).unwrap(),
        Page {
            items: vec![2, 3],
            next: Some("c".into())
        }
    );
    let last = PageRequest::new(1, Some("c".into())).unwrap();
    assert_eq!(
        page(values, &last).unwrap(),
        Page {
            items: vec![4],
            next: None
        }
    );
}

#[test]
fn store_refusals_preserve_the_lifecycle_and_quota_evidence() {
    let busy = SandboxStoreError::LifecycleBusy {
        status: SandboxStatus::Active,
        reason: SandboxLifecycleBlocker::CheckpointInProgress,
    };
    assert_eq!(
        busy.to_string(),
        "sandbox lifecycle is busy: Active (CheckpointInProgress)"
    );
    let full = SandboxStoreError::LimitReached {
        limit: 4,
        live: 4,
        usage: SandboxQuotaUsage {
            active: 3,
            retiring_charged: 1,
            retiring_released: 2,
        },
    };
    assert_eq!(full.to_string(), "sandbox limit reached: 4 of 4");
    assert_eq!(
        SandboxStoreError::InvalidPage.to_string(),
        "invalid page request"
    );
}

#[test]
fn maintenance_observation_is_read_only_and_sandbox_scoped() {
    let mut state: MemoryState = MemoryState::default();
    let first = SandboxId("first".into());
    let second = SandboxId("second".into());
    let observed = "2026-01-01T00:00:00Z";
    let later = "2026-01-01T00:00:01Z";
    state.sandbox_sessions.insert((first.clone(), "expired".into()), observed.into());
    state.sandbox_sessions.insert((first.clone(), "invalid".into()), "invalid".into());
    state.sandbox_sessions.insert((second.clone(), "active".into()), later.into());
    let original = state.sandbox_sessions.clone();
    assert_eq!(state.observe_open_sandbox_session(&first, observed), Ok(false));
    assert_eq!(state.observe_open_sandbox_session(&second, observed), Ok(true));
    assert_eq!(state.observe_open_sandbox_session(&second, later), Ok(false));
    assert_eq!(
        state.observe_open_sandbox_session(&first, "invalid"),
        Err(SandboxStoreError::InvalidTransaction("sandbox session observation is invalid"))
    );
    assert_eq!(state.sandbox_sessions, original);
}

#[test]
fn memory_session_admission_preserves_refusal_order_and_lease_expiry() {
    let first = SandboxId("sandbox-1".into());
    let second = SandboxId("sandbox-2".into());
    let expires = "2026-01-01T00:01:00Z";
    let renewed = "2026-01-01T00:02:00Z";
    let mut state: MemoryState = MemoryState::default();

    assert_eq!(
        state.open_sandbox_session(&first, "", expires, None),
        Err(SandboxStoreError::InvalidTransaction(
            "sandbox session request is invalid"
        ))
    );
    assert_eq!(
        state.open_sandbox_session(&first, "desktop", expires, None),
        Err(SandboxStoreError::NotFound)
    );
    assert_eq!(
        state.open_sandbox_session(&first, "desktop", expires, Some(SandboxStatus::Paused)),
        Err(SandboxStoreError::Conflict)
    );
    state
        .open_sandbox_session(&first, "desktop", expires, Some(SandboxStatus::Active))
        .unwrap();
    assert_eq!(
        state.open_sandbox_session(&first, "desktop", renewed, Some(SandboxStatus::Active)),
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        state
            .sandbox_sessions
            .get(&(first.clone(), "desktop".into()))
            .map(String::as_str),
        Some(expires)
    );

    let mut candidate = state.clone();
    candidate
        .renew_sandbox_session(&first, "desktop", renewed)
        .unwrap();
    candidate
        .open_sandbox_session(&second, "desktop", expires, Some(SandboxStatus::Active))
        .unwrap();
    assert_eq!(
        candidate.has_open_sandbox_session(&first, "invalid"),
        Err(SandboxStoreError::InvalidTransaction(
            "sandbox session observation is invalid"
        ))
    );
    assert_eq!(candidate.sandbox_sessions.len(), 2);
    assert!(candidate.has_open_sandbox_session(&first, expires).unwrap());
    assert!(!candidate
        .has_open_sandbox_session(&second, expires)
        .unwrap());
    assert_eq!(candidate.sandbox_sessions.len(), 1);
    assert_eq!(
        candidate.renew_sandbox_session(&second, "desktop", renewed),
        Err(SandboxStoreError::NotFound)
    );
    assert!(!state.has_open_sandbox_session(&first, expires).unwrap());
    candidate.close_sandbox_session(&first, "desktop").unwrap();
    candidate.close_sandbox_session(&first, "desktop").unwrap();
    assert!(candidate.sandbox_sessions.is_empty());
}

#[test]
fn record_writes_preserve_refusal_priority() {
    use cma_sandbox_domain::store::check_guarded_save;
    use SandboxStoreError::{Conflict, Duplicate, NotFound};

    assert_eq!(check_guarded_save(None, u64::MAX, 0), Err(NotFound));
    assert_eq!(check_guarded_save(Some(Err(Conflict)), 7, 8), Err(Conflict));
    assert_eq!(check_guarded_save(Some(Ok(7)), 6, 7), Err(Conflict));
    assert_eq!(check_guarded_save(Some(Ok(7)), 7, 9), Err(Conflict));
    assert_eq!(check_guarded_save(Some(Ok(7)), 7, 8), Ok(()));
    assert_eq!(check_guarded_save(Some(Ok(u64::MAX)), u64::MAX, 0), Err(Conflict));

    assert_eq!(check_record_creation(0, false), Err(Conflict));
    assert_eq!(check_record_creation(2, true), Err(Conflict));
    assert_eq!(check_record_creation(1, true), Err(Duplicate));
    assert_eq!(check_record_creation(1, false), Ok(()));
    use cma_sandbox_domain::store::check_reserved_creation;
    assert_eq!(check_reserved_creation(true, 0, false), Err(Duplicate));
    assert_eq!(check_reserved_creation(true, u64::MAX, true), Err(Duplicate));
    assert_eq!(check_reserved_creation(false, 0, true), Err(Conflict));
    assert_eq!(check_reserved_creation(false, 1, true), Err(Duplicate));
    assert_eq!(check_reserved_creation(false, 1, false), Ok(()));
    assert_eq!(check_record_save(None, u64::MAX, 0), Err(NotFound));
    assert_eq!(
        check_record_save(Some(u64::MAX), u64::MAX, 0),
        Err(Conflict)
    );
    assert_eq!(check_record_save(Some(7), 6, 7), Err(Conflict));
    assert_eq!(check_record_save(Some(7), 7, 7), Err(Conflict));
    assert_eq!(check_record_save(Some(7), 7, 9), Err(Conflict));
    assert_eq!(check_record_save(Some(7), 7, 8), Ok(()));
    assert_eq!(
        check_record_save(Some(u64::MAX - 1), u64::MAX - 1, u64::MAX),
        Ok(())
    );
}

#[test]
fn activity_capture_distinguishes_retained_and_pending_work() {
    use cma_sandbox_domain::status::{AgentStatus, WorkspaceStatus};
    use cma_sandbox_domain::status::SandboxStatus;
    use cma_sandbox_domain::store::runtime_activity::{capture_agent_active, capture_sandbox_active, capture_workspace_active};
    use SandboxStatus::{Active, Failed, Paused, Pausing, Provisioning, Retired, Retiring, Reviving, Rotating};
    for status in [Provisioning, Pausing, Reviving, Rotating, Retiring] {
        assert!(capture_sandbox_active(status, false, false));
        assert!(!capture_sandbox_active(status, false, true));
    }
    for status in [Active, Paused, Failed, Retired] {
        assert!(!capture_sandbox_active(status, false, false));
        assert!(capture_sandbox_active(status, true, false));
    }
    for status in [WorkspaceStatus::Preparing, WorkspaceStatus::Removing] {
        assert!(capture_workspace_active(status, false));
    }
    for status in [WorkspaceStatus::Ready, WorkspaceStatus::Removed, WorkspaceStatus::Failed] {
        assert!(!capture_workspace_active(status, false));
        assert!(capture_workspace_active(status, true));
    }
    for status in [
        AgentStatus::Starting, AgentStatus::Working, AgentStatus::WaitingApproval,
        AgentStatus::Stopping, AgentStatus::Restarting, AgentStatus::Deleting,
    ] {
        assert!(capture_agent_active(status, true, 0, None, false, None, 0));
    }
    for status in [AgentStatus::Ready, AgentStatus::Paused, AgentStatus::Stopped, AgentStatus::Failed] {
        assert!(!capture_agent_active(status, true, 0, None, false, None, 0));
        assert!(capture_agent_active(status, true, 0, Some(1), false, None, 0));
    }
    let deleted = AgentStatus::Deleted;
    assert!(!capture_agent_active(deleted, true, 0, Some(1), false, Some("t"), 0));
    assert!(capture_agent_active(deleted, true, 0, None, false, None, 0));
    assert!(capture_agent_active(deleted, true, 0, None, false, Some("t"), 1));
    assert!(capture_agent_active(deleted, false, 0, None, false, Some("t"), 0));
    assert!(capture_agent_active(deleted, true, 1, None, false, Some("t"), 0));
    assert!(capture_agent_active(deleted, true, 0, None, true, Some("t"), 0));
}

#[test]
fn activity_window_respects_uncertainty_and_checked_time() {
    use cma_sandbox_domain::store::runtime_activity::{
        activity_window_is_current, capture_lease_active, capture_watermark_seconds, valid_capture_interval, RuntimeActivityStamp,
    };

    assert_eq!(capture_lease_active(None, 0), None);
    assert_eq!(capture_watermark_seconds(-1_000), None);
    assert_eq!(capture_watermark_seconds(-999), Some(0));
    assert_eq!(capture_watermark_seconds(1_999), Some(1));
    assert_eq!(capture_watermark_seconds(4_294_967_295_999), Some(u32::MAX));
    assert_eq!(capture_watermark_seconds(4_294_967_296_000), None);
    assert_eq!(capture_watermark_seconds(i64::MIN), None);
    let stamp = RuntimeActivityStamp {
        capture_started_at_ms: 1, capture_completed_at_ms: 3,
        watermark_seconds: 1, watermark_increment: 0, storage_incarnation: "storage",
    };
    assert!(stamp.matches_retained(&stamp));
    let later = RuntimeActivityStamp { watermark_increment: 1, ..stamp };
    assert!(!stamp.matches_retained(&later));
    assert_eq!(capture_lease_active(Some(1), 999), Some(true));
    assert_eq!(capture_lease_active(Some(1), 1_000), Some(false));
    assert_eq!(capture_lease_active(Some(9_223_372_036_854_775), i64::MAX), Some(false));
    assert_eq!(capture_lease_active(Some(9_223_372_036_854_776), 0), None);
    assert!(valid_capture_interval(1, 5_001));
    assert!(valid_capture_interval(i64::MAX, i64::MAX));
    assert!(!valid_capture_interval(1, 5_002));
    assert!(!valid_capture_interval(0, 0));
    assert!(!valid_capture_interval(i64::MIN, i64::MAX));
    assert!(!valid_capture_interval(2, 1));

    let current = |at| activity_window_is_current(100_000, 1_002_000, 1_003_000, 1_000, at);
    assert!(current(1_004_000));
    assert!(current(1_031_000));
    assert!(!current(1_003_999));
    assert!(!current(1_031_001));
    assert!(!activity_window_is_current(
        100_001, 1_002_000, 1_003_000, 1_000, 1_004_000
    ));
    assert!(!activity_window_is_current(
        i64::MAX,
        i64::MAX,
        i64::MAX,
        1,
        i64::MAX
    ));
    assert!(!activity_window_is_current(1, i64::MIN, 1, 1, 2));
    assert!(!activity_window_is_current(
        1,
        i64::MAX - 1,
        i64::MAX,
        1,
        i64::MAX
    ));
    assert!(!activity_window_is_current(i64::MIN, 1, 1, 0, 1));
    assert!(activity_window_is_current(
        1,
        i64::MAX,
        i64::MAX,
        0,
        i64::MAX
    ));
}

#[test]
fn retained_history_checks_preserve_refusal_priority() {
    use cma_sandbox_domain::store::{check_retained_entry, history_fault_error, HistoryFault, RetainedStream};
    use RetainedStream::{AgentMaintenance, AgentReconciliation, SandboxMaintenance};
    for stream in [AgentMaintenance, AgentReconciliation, SandboxMaintenance] {
        assert_eq!(check_retained_entry(stream, Some(0), 1, "a", "a"), Ok(()));
        assert_eq!(check_retained_entry(stream, Some(u64::MAX - 1), u64::MAX, "a", "a"), Ok(()));
        for index in [None, Some(u64::MAX), Some(0)] {
            assert_eq!(check_retained_entry(stream, index, 2, "a", "a"), Err(HistoryFault::Sequence));
        }
    }
    let refusal = |stream, index, sequence| {
        check_retained_entry(stream, index, sequence, "a", "b").map_err(history_fault_error)
    };
    let wrong_agent = Err(SandboxStoreError::Corrupt("stored Agent log disagrees with its Agent".into()));
    let wrong_sandbox = Err(SandboxStoreError::Corrupt("stored Sandbox event disagrees with its Sandbox".into()));
    assert_eq!(refusal(AgentMaintenance, Some(0), 1), wrong_agent);
    assert_eq!(refusal(SandboxMaintenance, Some(0), 1), wrong_sandbox);
    for index in [Some(0), None, Some(u64::MAX)] {
        assert_eq!(refusal(AgentMaintenance, index, 2), Err(SandboxStoreError::SequenceConflict));
        assert_eq!(refusal(SandboxMaintenance, index, 2), Err(SandboxStoreError::SequenceConflict));
        assert_eq!(refusal(AgentReconciliation, index, 2), wrong_agent);
    }
}

#[test]
fn event_history_keeps_order_and_checks_sequence_bounds() {
    use cma_sandbox_domain::store::sandbox_event_sequence;

    assert_eq!(sandbox_event_sequence(false, None), Err(SandboxStoreError::NotFound));
    assert_eq!(
        sandbox_event_sequence(false, Some(u64::MAX)),
        Err(SandboxStoreError::NotFound)
    );
    assert_eq!(
        sandbox_event_sequence(true, None),
        Err(SandboxStoreError::SequenceConflict)
    );
    assert_eq!(
        sandbox_event_sequence(true, Some(u64::MAX)),
        Err(SandboxStoreError::SequenceConflict)
    );
    assert_eq!(sandbox_event_sequence(true, Some(0)), Ok(1));
    assert_eq!(sandbox_event_sequence(true, Some(u64::MAX - 1)), Ok(u64::MAX));
    let events = [(3, "third"), (1, "first"), (2, "second"), (4, "fourth")];
    assert_eq!(
        bounded_events(Some(&events), 1, 2, |event| event.0),
        Ok(vec![(3, "third"), (2, "second")]),
    );
    assert_eq!(
        bounded_events::<u64>(None, 0, 0, |event| *event),
        Err(SandboxStoreError::InvalidPage)
    );
    assert_eq!(
        bounded_events::<u64>(None, 0, 1, |event| *event),
        Ok(vec![])
    );
    assert_eq!(next_event_sequence(0), Ok(1));
    assert_eq!(next_event_sequence(u64::MAX - 1), Ok(u64::MAX));
    assert_eq!(
        next_event_sequence(u64::MAX),
        Err(SandboxStoreError::SequenceConflict)
    );
}

#[test]
fn stop_reasons_preserve_their_stored_names() {
    use cma_sandbox_domain::store::AgentStopReason;
    use AgentStopReason::*;

    for (reason, label) in [
        (Owner, "owner"),
        (Operator, "operator"),
        (RuntimeLost, "runtime_lost"),
        (SandboxRetired, "sandbox_retired"),
        (BindingRetired, "binding_retired"),
        (Failed, "failed"),
    ] {
        assert_eq!(reason.as_str(), label);
        assert_eq!(serde_json::to_value(&reason).unwrap(), json!(label));
        assert_eq!(
            serde_json::from_value::<AgentStopReason>(json!(label)).unwrap(),
            reason
        );
    }
    assert!(serde_json::from_value::<AgentStopReason>(json!("retired")).is_err());
}

#[test]
fn workspace_store_preserves_name_scope_execution_and_revision_order() {
    use cma_sandbox_domain::execution::ProvisioningExecution;
    use cma_sandbox_domain::profiles::{
        WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot,
    };
    use cma_sandbox_domain::status::WorkspaceStatus;
    use cma_sandbox_domain::workspace::{Workspace, WorkspaceOrigin, WorkspaceSource};
    use cma_sandbox_domain::workspace_work::WorkspaceWorkState;
    use cma_types::{SubjectId, WorkspaceId, WorkspaceProfileId};

    let now = "2026-01-01T00:00:00Z";
    let sandbox = SandboxId("sandbox-a".into());
    let mut original = Workspace {
        id: WorkspaceId("workspace-b".into()),
        sandbox_id: sandbox.clone(),
        owner: SubjectId::new("owner"),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId("profile-a".into()),
            revision: 1,
            digest: "b".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory {
                    name: "project".into(),
                },
                name: "project".into(),
                setup_commands: vec![],
                agent_profiles: vec![],
            },
        },
        name: "project".into(),
        path: "/home/cma/project".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: None,
        status: WorkspaceStatus::Ready,
        work: WorkspaceWorkState::new(now.into()),
        next_worktree_number: 1,
        created_at: now.into(),
        ready_at: Some(now.into()),
        failed: None,
        removed_at: None,
        revision: 1,
    };
    original.work.execution = Some(ProvisioningExecution::default());
    let mut state: MemoryState = MemoryState::default();
    state.create_workspace(original.clone()).unwrap();
    let mut replacement = original.clone();
    replacement.id = WorkspaceId("workspace-a".into());
    replacement.revision = 9;
    assert_eq!(
        state.create_workspace(replacement.clone()),
        Err(SandboxStoreError::Duplicate)
    );
    assert_eq!(
        state.save_workspace(1, replacement.clone()),
        Err(SandboxStoreError::NotFound)
    );
    let mut other = replacement.clone();
    other.sandbox_id = SandboxId("sandbox-b".into());
    other.id = WorkspaceId("workspace-c".into());
    other.revision = 1;
    state.create_workspace(other).unwrap();
    let mut changed = original.clone();
    changed.revision = 2;
    changed.work.execution = None;
    assert_eq!(
        state.save_workspace(1, changed),
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(state.get_workspace(&original.id), Some(original.clone()));
    let mut removed = original.clone();
    removed.revision = 2;
    removed.status = WorkspaceStatus::Removed;
    removed.removed_at = Some(now.into());
    assert_eq!(
        state.save_workspace(0, removed.clone()),
        Err(SandboxStoreError::Conflict)
    );
    state.save_workspace(1, removed.clone()).unwrap();
    assert_eq!(
        state.create_workspace(replacement.clone()),
        Err(SandboxStoreError::Conflict)
    );
    replacement.revision = 1;
    state.create_workspace(replacement.clone()).unwrap();
    assert_eq!(state.hierarchy_counts(&sandbox).workspaces, 2);
    assert_eq!(state.hierarchy_counts(&SandboxId("sandbox-b".into())).workspaces, 1);
    let first = state
        .list_workspaces(&sandbox, &PageRequest::new(1, None).unwrap())
        .unwrap();
    assert_eq!(first.items, vec![replacement]);
    assert_eq!(first.next.as_deref(), Some("workspace-a"));
    let last = state
        .list_workspaces(&sandbox, &PageRequest::new(1, first.next).unwrap())
        .unwrap();
    assert_eq!(
        last,
        Page {
            items: vec![removed],
            next: None
        }
    );
}

#[test]
fn worktree_store_checks_workspace_name_before_revision_and_pages_by_id() {
    use cma_sandbox_domain::status::WorktreeStatus;
    use cma_sandbox_domain::worktree::Worktree;
    use cma_types::{SubjectId, WorkspaceId, WorktreeId};

    let workspace = WorkspaceId("workspace-a".into());
    let first = Worktree {
        id: WorktreeId("worktree-b".into()),
        workspace_id: workspace.clone(),
        sandbox_id: SandboxId("sandbox-1".into()),
        owner: SubjectId("owner".into()),
        name: "wt-1".into(),
        path: "/home/cma/project/.worktrees/wt-1".into(),
        branch: "cma/wt-1".into(),
        base_commit: "a".repeat(40),
        status: WorktreeStatus::Ready,
        agent_id: None,
        revision: 1,
    };
    let mut state: MemoryState = MemoryState::default();
    state.create_worktree(first.clone()).unwrap();
    let mut duplicate = first.clone();
    duplicate.id = WorktreeId("worktree-a".into());
    duplicate.revision = 2;
    assert_eq!(
        state.create_worktree(duplicate.clone()),
        Err(SandboxStoreError::Duplicate)
    );
    duplicate.name = "wt-2".into();
    assert_eq!(
        state.create_worktree(duplicate.clone()),
        Err(SandboxStoreError::Conflict)
    );
    duplicate.revision = 1;
    state.create_worktree(duplicate.clone()).unwrap();

    let mut other = first.clone();
    other.id = WorktreeId("worktree-c".into());
    other.workspace_id = WorkspaceId("workspace-b".into());
    state.create_worktree(other).unwrap();
    assert_eq!(state.hierarchy_counts(&first.sandbox_id).worktrees, 3);
    let mut children = state.workspace_hierarchy_worktrees(&workspace);
    children.sort_by_key(|row| row.id.to_string());
    assert_eq!(children, vec![duplicate.clone(), first.clone()]);
    let page = state
        .list_worktrees(&workspace, &PageRequest::new(1, None).unwrap())
        .unwrap();
    assert_eq!(page.items, vec![duplicate]);
    assert_eq!(page.next.as_deref(), Some("worktree-a"));
    let mut updated = first.clone();
    updated.revision = 2;
    assert_eq!(
        state.save_worktree(0, updated.clone()),
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(state.get_worktree(&first.id), Some(first));
    state.save_worktree(1, updated.clone()).unwrap();
    let request = PageRequest::new(1, page.next).unwrap();
    assert_eq!(
        state.list_worktrees(&workspace, &request).unwrap(),
        Page {
            items: vec![updated],
            next: None
        }
    );
}

#[test]
fn agent_store_checks_creation_evidence_before_worktree_and_pages_only_the_owner() {
    use cma_sandbox_domain::agent_skill_records::AgentSkillInstallation;
    use cma_sandbox_domain::profiles::{SkillRef, SkillSource};
    use cma_sandbox_domain::status::AgentStatus;
    use cma_sandbox_domain::store::{agent_occupies_worktree, check_fresh_agent};
    use cma_types::{AgentId, SkillId, SubjectId, WorktreeId};

    assert_eq!(
        check_fresh_agent(false, 0, 1),
        Err(SandboxStoreError::Conflict)
    );
    assert!(agent_occupies_worktree("a", "a", AgentStatus::Failed));
    assert!(!agent_occupies_worktree("a", "a", AgentStatus::Deleted));
    assert!(!agent_occupies_worktree("a", "b", AgentStatus::Ready));
    let now = "2026-01-01T00:00:00Z";
    let owner = SubjectId("owner".into());
    let first = sample_agent(&owner, now);
    let mut state: MemoryState = MemoryState::default();
    state.create_agent(first.clone()).unwrap();
    let mut replacement = first.clone();
    replacement.id = AgentId("agent-a".into());
    replacement.revision = 2;
    replacement.work.resolved_skills = Some(vec![]);
    assert_eq!(
        state.create_agent(replacement.clone()),
        Err(SandboxStoreError::Conflict)
    );
    replacement.work.resolved_skills = None;
    replacement
        .work
        .live_skills
        .push(AgentSkillInstallation::new(SkillRef {
            source: SkillSource::Ornn,
            id: SkillId("skill-1".into()),
            version: None,
        }));
    assert_eq!(
        state.create_agent(replacement.clone()),
        Err(SandboxStoreError::Conflict)
    );
    replacement.work.live_skills.clear();
    assert_eq!(
        state.create_agent(replacement.clone()),
        Err(SandboxStoreError::Duplicate)
    );
    assert_eq!(state.agents.len(), 1);
    assert_eq!(state.agents[&first.id], first);

    let mut deleted = first.clone();
    deleted.status = AgentStatus::Deleted;
    deleted.deleted_at = Some(now.into());
    deleted.revision = 2;
    let save = |state: &mut MemoryState, expected: u64| -> Result<(), SandboxStoreError> {
        cma_sandbox_domain::save_record!(state, agents, first.id.clone(), expected, deleted.clone())
    };
    assert_eq!(save(&mut state, 0), Err(SandboxStoreError::Conflict));
    assert_eq!(state.agents[&first.id], first);
    save(&mut state, 1).unwrap();
    assert_eq!(
        state.create_agent(replacement.clone()),
        Err(SandboxStoreError::Conflict)
    );
    replacement.revision = 1;
    state.create_agent(replacement.clone()).unwrap();
    let mut foreign = first.clone();
    foreign.id = AgentId("agent-0".into());
    foreign.worktree_id = WorktreeId("worktree-2".into());
    foreign.owner = SubjectId("other".into());
    foreign.sandbox_id = SandboxId("sandbox-2".into());
    state.create_agent(foreign).unwrap();
    assert_eq!(state.hierarchy_counts(&first.sandbox_id).agents, 2);
    assert_eq!(state.hierarchy_counts(&SandboxId("sandbox-2".into())).agents, 1);
    let mut rows = state
        .sandbox_agent_rows(&first.sandbox_id)
        .map(|row| row.unwrap().1.clone())
        .collect::<Vec<_>>();
    rows.sort_by_key(|agent| agent.id.to_string());
    assert_eq!(rows, vec![replacement.clone(), deleted.clone()]);
    let mut corrupt = state.clone();
    let key = AgentId("wrong-key".into());
    corrupt.agents.insert(key, first.clone());
    assert_eq!(corrupt.sandbox_agent_rows(&SandboxId("sandbox-2".into())).count(), 1);
    assert_eq!(
        corrupt.sandbox_agent_rows(&first.sandbox_id).collect::<Result<Vec<_>, _>>(),
        Err(SandboxStoreError::Corrupt("stored Agent key disagrees with its identity".into()))
    );
    let head = page(
        state.agent_page_values(&owner),
        &PageRequest::new(1, None).unwrap(),
    )
    .unwrap();
    assert_eq!(head.items, vec![replacement]);
    assert_eq!(head.next.as_deref(), Some("agent-a"));
    let tail = page(
        state.agent_page_values(&owner),
        &PageRequest::new(1, head.next).unwrap(),
    )
    .unwrap();
    assert_eq!(
        tail,
        Page {
            items: vec![deleted],
            next: None
        }
    );
}

#[test]
fn activity_source_and_watermark_boundaries() {
    use cma_sandbox_domain::store::runtime_activity::{
        activity_source_qualified, activity_watermark_preserved, valid_activity_header,
        valid_activity_identity, valid_activity_source_name, RuntimeActivityCoverage,
        RuntimeActivityDesktop, RuntimeActivitySourceContext,
    };
    use RuntimeActivityCoverage::{MemoryFixtureV1, MonotonicWritersV1, Unqualified};
    for valid in [MemoryFixtureV1, MonotonicWritersV1] {
        assert!(activity_source_qualified(1, false, 1_000, &valid));
        assert!(!activity_source_qualified(1, false, 1_001, &valid));
        assert!(!activity_source_qualified(1, true, 0, &valid));
        assert!(!activity_source_qualified(0, false, 0, &valid));
        assert!(!activity_source_qualified(2, false, 0, &valid));
    }
    assert!(!activity_source_qualified(1, false, 0, &Unqualified));
    let source = RuntimeActivitySourceContext {
        source_id: "source".into(),
        adapter_version: "1".into(),
        policy_id: "policy".into(),
        producer_id: "producer".into(),
        database_id: "db".into(),
        api_image: "image".into(),
        source_revision: "revision".into(),
        process_incarnation: "process".into(),
        serving_processes: 1,
        replica_mode: false,
        clock_uncertainty_ms: 1_000,
        coverage: MemoryFixtureV1,
    };
    assert_eq!(source.validate(), Ok(()));
    assert!(source.matches_observation(&source));
    let mut other = source.clone();
    other.coverage = MonotonicWritersV1;
    assert_eq!(other.validate(), Ok(()));
    assert!(!source.matches_observation(&other));
    other = source.clone();
    other.clock_uncertainty_ms = 999;
    assert!(!source.matches_observation(&other));
    other = source.clone();
    other.serving_processes = 2;
    assert!(!source.matches_observation(&other));
    other = source.clone();
    other.replica_mode = true;
    assert!(!source.matches_observation(&other));
    let desktop = RuntimeActivityDesktop {
        process_incarnation: "p".into(),
        tracking_incarnation: "t".into(),
        activity_epoch: 1,
        opening_or_open: 0,
    };
    assert!(desktop.matches_observation(&desktop));
    let mut changed = desktop.clone();
    changed.activity_epoch += 1;
    assert!(!desktop.matches_observation(&changed));
    changed = desktop.clone();
    changed.opening_or_open = 1;
    assert!(!desktop.matches_observation(&changed));
    changed = desktop.clone();
    changed.tracking_incarnation = "new".into();
    assert!(!desktop.matches_observation(&changed));
    changed = desktop.clone();
    changed.process_incarnation = "new".into();
    assert!(!desktop.matches_observation(&changed));
    let invalid = Err(SandboxStoreError::InvalidTransaction(
        "runtime activity coverage is incomplete or changed",
    ));
    for field in [
        "source_id", "adapter_version", "policy_id", "producer_id", "database_id", "api_image",
        "source_revision", "process_incarnation",
    ] {
        let mut stored = serde_json::to_value(&source).unwrap();
        stored[field] = json!("");
        let changed: RuntimeActivitySourceContext = serde_json::from_value(stored).unwrap();
        assert!(!source.matches_observation(&changed), "{field}");
        assert_eq!(changed.validate(), invalid, "{field}");
    }
    for name in ["", "  ", "\u{2003}", "a\x00", "a\x1f", "a\x7f", "a\u{9f}"] {
        assert!(!valid_activity_source_name(name));
    }
    assert!(valid_activity_source_name(" a\u{a0}"));
    assert!(valid_activity_source_name(&"é".repeat(256)));
    assert!(!valid_activity_source_name(&"é".repeat(257)));
    assert!(valid_activity_identity(" "));
    assert!(!valid_activity_identity(""));
    assert!(valid_activity_identity(&"x".repeat(512)));
    assert!(!valid_activity_identity(&"x".repeat(513)));
    assert!(valid_activity_header(
        1, 5_001, 1, "db", "p", "p", "tracker"
    ));
    assert!(!valid_activity_header(
        1, 5_002, 1, "db", "p", "p", "tracker"
    ));
    assert!(!valid_activity_header(
        1, 5_001, 0, "db", "p", "p", "tracker"
    ));
    assert!(!valid_activity_header(
        1, 5_001, 1, "db", "p", "q", "tracker"
    ));
    assert!(!valid_activity_header(1, 5_001, 1, "", "p", "p", "tracker"));
    assert!(!valid_activity_header(1, 5_001, 1, "db", "p", "p", ""));
    assert!(activity_watermark_preserved(10, 5, 10, 5));
    assert!(activity_watermark_preserved(10, 5, 10, 6));
    assert!(!activity_watermark_preserved(10, 5, 10, 4));
    assert!(activity_watermark_preserved(10, u32::MAX, 11, 0));
    assert!(!activity_watermark_preserved(11, 0, 10, u32::MAX));
}

#[test]
fn session_dimensions_and_time_boundaries() {
    use cma_sandbox_domain::store::{
        check_session_dimensions, check_session_lease, check_session_observation,
        check_session_open, session_survives_observation,
    };

    let invalid = SandboxStoreError::InvalidTransaction("sandbox session request is invalid");
    assert_eq!(check_session_dimensions("sandbox", &"é".repeat(64)), Ok(()));
    assert_eq!(
        check_session_dimensions("sandbox", &"é".repeat(65)),
        Err(invalid.clone())
    );
    assert_eq!(
        check_session_dimensions("sandbox", "  \u{2003}"),
        Err(invalid.clone())
    );
    assert_eq!(
        check_session_dimensions("\t", "session"),
        Err(invalid.clone())
    );
    assert_eq!(
        check_session_dimensions("sandbox", &format!("{} ", "a".repeat(128))),
        Err(invalid.clone())
    );
    assert_eq!(check_session_lease(None), Err(invalid));
    assert_eq!(check_session_lease(Some(0)), Ok(()));
    assert_eq!(
        check_session_open(None, true),
        Err(SandboxStoreError::NotFound)
    );
    assert_eq!(
        check_session_open(Some(SandboxStatus::Active), true),
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        check_session_open(Some(SandboxStatus::Paused), false),
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        check_session_open(Some(SandboxStatus::Active), false),
        Ok(())
    );
    assert_eq!(
        check_session_observation(None),
        Err(SandboxStoreError::InvalidTransaction(
            "sandbox session observation is invalid"
        ))
    );
    assert_eq!(check_session_observation(Some(u64::MAX)), Ok(u64::MAX));
    assert!(!session_survives_observation(None, 0));
    assert!(!session_survives_observation(Some(5), 5));
    assert!(session_survives_observation(Some(6), 5));
}

#[test]
fn page_selection_and_history_boundaries() {
    use cma_sandbox_domain::store::{
        check_store_page_limit, event_is_after, store_key_after_cursor, store_page_selection,
    };

    assert_eq!(
        check_store_page_limit(0),
        Err(SandboxStoreError::InvalidPage)
    );
    assert_eq!(check_store_page_limit(1), Ok(1));
    assert_eq!(check_store_page_limit(200), Ok(200));
    assert_eq!(
        check_store_page_limit(201),
        Err(SandboxStoreError::InvalidPage)
    );
    assert_eq!(store_page_selection(0, 1), (0, None));
    assert_eq!(store_page_selection(2, 0), (0, None));
    assert_eq!(store_page_selection(2, 2), (2, None));
    assert_eq!(store_page_selection(3, 2), (2, Some(1)));
    assert_eq!(store_page_selection(usize::MAX, 200), (200, Some(199)));
    assert!(store_key_after_cursor(b"", None));
    assert!(!store_key_after_cursor(b"", Some(b"")));
    assert!(store_key_after_cursor(b"aa", Some(b"a")));
    assert!(!store_key_after_cursor(b"a", Some(b"aa")));
    assert!(store_key_after_cursor("é".as_bytes(), Some(b"z")));
    assert!(!store_key_after_cursor("é".as_bytes(), Some("é".as_bytes())));
    let values = vec![
        ("é".to_owned(), 4),
        ("aa".to_owned(), 2),
        ("".to_owned(), 0),
        ("a".to_owned(), 1),
        ("z".to_owned(), 3),
    ];
    assert_eq!(
        page(values, &PageRequest::new(2, Some("a".into())).unwrap()).unwrap(),
        Page { items: vec![2, 3], next: Some("z".into()) }
    );
    assert!(!event_is_after(7, 7));
    assert!(event_is_after(8, 7));
    assert!(!event_is_after(6, 7));
    assert!(!event_is_after(u64::MAX, u64::MAX));
    assert_eq!(bounded_events(Some(&[1, 2, 3]), 1, 1, |n| *n), Ok(vec![2]));
    let values = vec![
        ("b".to_string(), 1),
        ("a".to_string(), 2),
        ("b".to_string(), 3),
    ];
    let request = PageRequest::new(2, None).unwrap();
    let first = page(values.clone(), &request).unwrap();
    assert_eq!(first.items, vec![2, 1]);
    assert_eq!(first.next.as_deref(), Some("b"));
    let next = PageRequest::new(2, first.next).unwrap();
    assert_eq!(
        page(values, &next).unwrap(),
        Page {
            items: vec![],
            next: None
        }
    );
}

#[test]
fn activity_vector_requires_complete_row_and_log_stamps() {
    use cma_sandbox_domain::store::runtime_activity::{
        activity_agent_member, activity_rows_match, activity_sequence_matches, ActivityRowObservation, RuntimeActivityCounter,
        RuntimeActivityRecord, RuntimeActivityVector,
    };

    let sandbox = RuntimeActivityRecord {
        id: "sandbox".into(),
        metadata_sha256: "a".repeat(64),
        revision: Some(1),
        last_seq: Some(0),
        counters: Default::default(),
        active: false,
    };
    let invalid = Err(SandboxStoreError::InvalidTransaction(
        "runtime activity coverage is incomplete or changed",
    ));
    use RuntimeActivityCounter::*;
    let counters = [
        Desktop, CommandAdmission, ConversationAdmission, ConversationReopen, WorkspaceAdmission,
        OwnedWorkspaceAdmission, Maintenance, WorkNextFence, CommandLastOrder, CommandNextFence,
        LogProjectionThrough,
    ];
    for (index, counter) in counters.into_iter().enumerate() {
        assert_eq!(counter.index(), index);
    }
    let missing = ActivityRowObservation {
        id: "agent", metadata_sha256: "digest", revision: Some(1), last_seq: Some(0),
        active: false, counters: [None; 11],
    };
    assert!(activity_rows_match(&missing, &missing));
    let equal = |(left, right): (&u64, &u64)| left == right;
    assert!(activity_sequence_matches(&[1, 2, 3], &[1, 2, 3], equal));
    assert!(!activity_sequence_matches(&[1, 2, 3], &[1, 3, 2], equal));
    assert!(!activity_sequence_matches(&[1, 2, 3], &[1, 2], equal));
    for index in 0..11 {
        let mut null = missing;
        null.counters[index] = Some(None);
        let mut zero = missing;
        zero.counters[index] = Some(Some(0));
        assert!(!activity_rows_match(&missing, &null));
        assert!(!activity_rows_match(&missing, &zero));
        assert!(!activity_rows_match(&null, &zero));
    }
    let mut row = sandbox.clone();
    row.id = " ".into();
    row.revision = None;
    assert_eq!(row.validate(), Ok(()));
    row.revision = Some(0);
    assert_eq!(row.validate(), invalid);
    row.revision = Some(1);
    row.id = "é".repeat(256);
    assert_eq!(row.validate(), Ok(()));
    row.id.push('x');
    assert_eq!(row.validate(), invalid);
    row.id = "a\u{9f}".into();
    assert_eq!(row.validate(), invalid);
    row.id = "agent".into();
    row.metadata_sha256 = "A".repeat(64);
    assert_eq!(row.validate(), invalid);
    row.metadata_sha256 = "b".repeat(64);

    let mut vector = RuntimeActivityVector {
        sandbox_id: SandboxId("sandbox".into()),
        sandbox,
        workspaces: vec![],
        agents: vec![row.clone()],
        command_orders: vec![],
        commands: vec![],
        log_heads: vec![],
        log_tails: vec![],
        desktop_leases: vec![],
    };
    assert_eq!(vector.validate(), Ok(()));
    assert!(activity_agent_member(&["agent-a", "agent-b"], "agent-b"));
    assert!(!activity_agent_member(&["agent-a", "agent-b"], "agent"));
    assert!(!activity_agent_member(&[], "agent"));
    let mut lane = row.clone();
    lane.id = "outside".into();
    vector.command_orders.push(lane.clone());
    assert_eq!(vector.validate(), invalid);
    vector.command_orders.clear();
    vector.commands.push(lane.clone());
    assert_eq!(vector.validate(), Ok(()));
    vector.commands.clear();
    vector.log_heads.push(lane);
    assert_eq!(vector.validate(), invalid);
    vector.log_heads.clear();
    vector.sandbox.last_seq = None;
    assert_eq!(vector.validate(), invalid);
    vector.sandbox.last_seq = Some(0);
    vector.sandbox.id = "other".into();
    assert_eq!(vector.validate(), invalid);
    vector.sandbox.id = "sandbox".into();
    vector.log_heads.push(row.clone());
    assert_eq!(vector.validate(), Ok(()));
    vector.log_tails.push(row.clone());
    assert_eq!(vector.validate(), invalid);
    vector.log_heads.clear();
    vector.log_tails[0].last_seq = None;
    assert_eq!(vector.validate(), invalid);
    vector.agents[0].last_seq = Some(1);
    vector.log_tails.clear();
    assert_eq!(vector.validate(), invalid);
    row.last_seq = Some(1);
    vector.log_tails.push(row);
    assert_eq!(vector.validate(), Ok(()));
    vector.log_tails[0].id = "unowned".into();
    assert_eq!(vector.validate(), invalid);
}

#[test]
fn store_name_scope_and_retirement_boundaries() {
    use cma_sandbox_domain::store::{
        store_page_key, store_parent_matches, workspace_name_occupied, worktree_name_occupied,
    };

    assert!(store_parent_matches("one", "one"));
    assert!(!store_parent_matches("one", "ONE"));
    assert!(!store_parent_matches("one", "one "));
    assert_eq!(store_page_key("one", "one", "row-1"), Some("row-1"));
    assert_eq!(store_page_key("one", "one", ""), Some(""));
    assert_eq!(store_page_key("one", "ONE", "row-1"), None);
    assert!(workspace_name_occupied("a", "n", "a", "n", false));
    assert!(!workspace_name_occupied("a", "n", "a", "n", true));
    assert!(!workspace_name_occupied("a", "n", "b", "n", false));
    assert!(!workspace_name_occupied("a", "n", "a", "N", false));
    assert!(worktree_name_occupied("a", "n", "a", "n"));
    assert!(!worktree_name_occupied("a", "n", "b", "n"));
    assert!(!worktree_name_occupied("a", "n", "a", "N"));
}

#[test]
fn sandbox_store_preserves_direct_admission_and_owner_scope() {
    use cma_sandbox_domain::credential::{SandboxCredentialState, SandboxSignInState};
    use cma_sandbox_domain::profiles::{
        ModelAccess, SandboxProfileContent, SandboxProfileSnapshot,
    };
    use cma_sandbox_domain::provision::SandboxWorkState;
    use cma_sandbox_domain::sandbox::{Sandbox, SandboxLimits};
    use cma_sandbox_domain::sandbox_origin::SandboxOrigin;
    use cma_sandbox_domain::store::check_direct_sandbox_admission;
    use cma_types::{SandboxProfileId, SubjectId};

    let runtime = Err(SandboxStoreError::InvalidTransaction(
        "custom runtime authority requires retained migration admission",
    ));
    let services = Err(SandboxStoreError::InvalidTransaction(
        "service access requires an existing sandbox and an atomic grant",
    ));
    let origin = Err(SandboxStoreError::InvalidTransaction(
        "origin-bound sandboxes require atomic admission",
    ));
    assert_eq!(
        check_direct_sandbox_admission(true, false, true, true, true),
        runtime
    );
    assert_eq!(
        check_direct_sandbox_admission(false, true, true, true, true),
        runtime
    );
    assert_eq!(
        check_direct_sandbox_admission(false, false, true, false, true),
        services
    );
    assert_eq!(
        check_direct_sandbox_admission(false, false, false, true, true),
        services
    );
    let now = "2026-01-01T00:00:00Z";
    let owner = SubjectId("owner".into());
    let first: Sandbox<()> = Sandbox {
        id: SandboxId("sandbox-b".into()),
        owner: owner.clone(),
        name: "research".into(),
        origin: SandboxOrigin::Manual,
        profile: SandboxProfileSnapshot {
            id: SandboxProfileId("profile-1".into()),
            revision: 1,
            digest: "a".repeat(64),
            always_on: None,
            content: SandboxProfileContent {
                cpu_millis: 1_000,
                memory_mib: 2_048,
                runtime_image: None,
                service_scopes: vec![],
                agent_provider: Default::default(),
                model_access: ModelAccess::ChronoaiManaged,
                max_workspaces: 1,
                max_agents_per_workspace: 1,
                workspace_profiles: vec![],
                software_install_commands: vec![],
                environment_variables: vec![],
            },
        },
        status: SandboxStatus::Active,
        failure: None,
        runtime: None,
        credential: SandboxCredentialState {
            source: Default::default(),
            service_grants: vec![],
            service_scope: None,
            reaches: vec![],
            key_generation: 0,
            delivered: false,
            current: None,
            pending: None,
            revoke_debt: vec![],
            sign_in: SandboxSignInState::NotRequired,
        },
        work: SandboxWorkState::settled(now.into()),
        limits: SandboxLimits {
            max_workspaces: 1,
            max_agents_per_workspace: 1,
        },
        lifecycle: Default::default(),
        last_activity_at: now.into(),
        created_at: now.into(),
        updated_at: now.into(),
        retired_at: None,
        purge_after: None,
        revision: 1,
    };
    let mut state = MemoryState::default();
    state.create_sandbox(first.clone()).unwrap();
    let mut discovery = state.clone();
    let key = SandboxId("wrong-key".into());
    let mut keyed = MemoryState::default();
    keyed.sandboxes.insert(key.clone(), first.clone());
    assert_eq!(keyed.sandbox_page_values(&owner), vec![("sandbox-b".into(), first.clone())]);
    assert!(keyed.sandbox_page_values(&SubjectId("other".into())).is_empty());
    let mut other = first.clone();
    other.status = SandboxStatus::Retiring;
    discovery.sandboxes.insert(key.clone(), other);
    assert_eq!(
        discovery.sandbox_maintenance_values().unwrap(),
        vec![("sandbox-b".into(), first.id.clone())]
    );
    discovery.sandboxes.get_mut(&key).unwrap().status = SandboxStatus::Paused;
    assert_eq!(
        discovery.sandbox_maintenance_values(),
        Err(SandboxStoreError::Corrupt("stored Sandbox key disagrees with its identity".into()))
    );
    discovery.sandboxes.get_mut(&key).unwrap().status = SandboxStatus::Active;
    assert_eq!(
        discovery.sandbox_maintenance_values(),
        Err(SandboxStoreError::Corrupt("stored Sandbox key disagrees with its identity".into()))
    );
    let mut next = first.clone();
    next.id = SandboxId("sandbox-a".into());
    next.revision = 2;
    next.origin = SandboxOrigin::Trigger {
        launch_id: "launch".into(),
    };
    assert_eq!(state.create_sandbox(next.clone()), origin);
    next.origin = SandboxOrigin::Manual;
    assert_eq!(
        state.create_sandbox(next.clone()),
        Err(SandboxStoreError::Duplicate)
    );
    assert_eq!(state.get_sandbox(&first.id), Some(first.clone()));
    assert!(state.sandbox_name_in_use(&owner, "research"));
    assert!(!state.sandbox_name_in_use(&owner, "Research"));
    assert!(!state.sandbox_name_in_use(&SubjectId("other".into()), "research"));
    let mut foreign = first.clone();
    foreign.id = SandboxId("sandbox-c".into());
    foreign.owner = SubjectId("other".into());
    state.create_sandbox(foreign).unwrap();
    let mut candidate = state.clone();
    let snapshot = candidate.sandbox_hierarchy(&first.id).unwrap();
    assert_eq!(snapshot.sandbox, first);
    assert!(snapshot.workspaces.is_empty() && snapshot.worktrees.is_empty() && snapshot.agents.is_empty());
    let stored = candidate.sandboxes.get_mut(&first.id).unwrap();
    stored.retired_at = Some(now.into());
    stored.status = SandboxStatus::Retired;
    assert!(!candidate.sandbox_name_in_use(&owner, "research"));
    assert!(state.sandbox_name_in_use(&owner, "research"));
    assert_eq!(
        candidate.create_sandbox(next.clone()),
        Err(SandboxStoreError::Conflict)
    );
    next.revision = 1;
    candidate.create_sandbox(next.clone()).unwrap();
    let head = page(
        candidate.sandbox_page_values(&owner),
        &PageRequest::new(1, None).unwrap(),
    )
    .unwrap();
    assert_eq!(head.items, vec![next]);
    assert_eq!(head.next.as_deref(), Some("sandbox-a"));
    let tail = page(
        candidate.sandbox_page_values(&owner),
        &PageRequest::new(1, head.next).unwrap(),
    )
    .unwrap();
    assert_eq!(tail.items, vec![candidate.get_sandbox(&first.id).unwrap()]);
    assert_eq!(tail.next, None);

    use cma_sandbox_domain::sandbox_event::SandboxEventKind;
    let absent = SandboxId("absent".into());
    assert_eq!(
        candidate.append_sandbox_event(&absent, now.into(), SandboxEventKind::Created),
        Err(SandboxStoreError::NotFound)
    );
    assert!(!candidate.sandbox_events.contains_key(&absent));
    let first_event = candidate
        .append_sandbox_event(&first.id, now.into(), SandboxEventKind::Created)
        .unwrap();
    assert_eq!(first_event.seq, 1);
    assert_eq!(first_event.sandbox_id, first.id);
    assert_eq!(first_event.appended_at, now);
    assert_eq!(first_event.kind, SandboxEventKind::Created);
    let second = candidate
        .append_sandbox_event(
            &first.id,
            now.into(),
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Active,
                to: SandboxStatus::Retiring,
            },
        )
        .unwrap();
    assert_eq!(second.seq, 2);
    assert!(state.sandbox_events.is_empty());
    assert_eq!(candidate.read_sandbox_events(&first.id, 1, 1), Ok(vec![second]));
    assert_eq!(candidate.read_sandbox_events(&absent, 0, 1), Ok(vec![]));
    assert_eq!(
        candidate.read_sandbox_events(&absent, 0, 0),
        Err(SandboxStoreError::InvalidPage)
    );
}

#[test]
fn sandbox_retry_uses_first_failure_after_last_completed_lifecycle_step() {
    use cma_sandbox_domain::sandbox_event::{SandboxEvent, SandboxEventKind};

    let id = SandboxId("sandbox".into());
    let mut state: MemoryState = MemoryState::default();
    assert_eq!(state.lifecycle_retry_started_at(&id, "2026-01-01T00:00:00Z"), None);
    let entry = |seq, time: &str, tag: &str, kind: &str| SandboxEvent {
        sandbox_id: id.clone(),
        seq,
        appended_at: time.into(),
        kind: SandboxEventKind::Historical(json!({"type": tag, "step": {"kind": kind}})),
    };
    use cma_sandbox_domain::store::{lifecycle_retry_selection, lifecycle_retry_step, LifecycleRetryStep};
    assert_eq!(
        lifecycle_retry_selection(b"a", b"a", LifecycleRetryStep::Failed, 2, Some(4)),
        (true, Some(2))
    );
    assert_eq!(
        lifecycle_retry_selection(b"a", b"0", LifecycleRetryStep::Failed, 0, Some(4)),
        (false, Some(4))
    );
    assert_eq!(
        lifecycle_retry_selection(b"a", b"b", LifecycleRetryStep::Completed, 2, Some(4)),
        (false, Some(4))
    );
    let failed = "work_step_failed";
    let completed = "work_step_completed";
    let lifecycle = "run_lifecycle_operation";
    assert!(matches!(lifecycle_retry_step(Some(failed), Some(lifecycle)), LifecycleRetryStep::Failed));
    assert!(matches!(lifecycle_retry_step(Some(completed), Some(lifecycle)), LifecycleRetryStep::Completed));
    assert!(matches!(lifecycle_retry_step(None, Some(lifecycle)), LifecycleRetryStep::Other));
    assert!(matches!(lifecycle_retry_step(Some(failed), None), LifecycleRetryStep::Other));
    assert!(matches!(lifecycle_retry_step(Some(failed), Some("other")), LifecycleRetryStep::Other));
    state.sandbox_events.insert(id.clone(), vec![
        entry(1, "2026-01-01T00:00:01Z", failed, lifecycle),
        entry(2, "2026-01-01T00:00:02Z", completed, lifecycle),
        entry(3, "2026-01-01T00:00:03Z", failed, "other"),
        entry(4, "2026-01-01T00:00:04Z", failed, lifecycle),
        entry(5, "2026-01-01T00:00:05Z", completed, "other"),
        entry(6, "2026-01-01T00:00:06Z", failed, lifecycle),
    ]);
    assert_eq!(
        state.lifecycle_retry_started_at(&id, "2026-01-01T00:00:00Z").as_deref(),
        Some("2026-01-01T00:00:04Z")
    );
    assert_eq!(
        state.lifecycle_retry_started_at(&id, "2026-01-01T00:00:05Z").as_deref(),
        Some("2026-01-01T00:00:06Z")
    );
    assert_eq!(state.lifecycle_retry_started_at(&id, "2026-01-01T00:00:07Z"), None);
}

#[test]
fn activity_collections_limit_rows_and_require_strict_byte_order() {
    use cma_sandbox_domain::store::runtime_activity::{
        activity_ids_ordered, activity_row_available, activity_row_count_allowed, capture_log_count_matches,
        RuntimeActivityRecord, RuntimeActivityVector,
    };

    assert!(activity_row_count_allowed(0));
    assert!(activity_row_count_allowed(512));
    assert!(!activity_row_count_allowed(513));
    assert!(activity_row_available(511));
    assert!(!activity_row_available(512));
    assert!(!activity_row_available(usize::MAX));
    assert!(capture_log_count_matches(0, 0));
    assert!(capture_log_count_matches(4_096, 4_096));
    assert!(!capture_log_count_matches(4_097, 4_097));
    assert!(!capture_log_count_matches(4_095, 4_096));
    assert!(!capture_log_count_matches(3, 2));
    assert!(activity_ids_ordered(b"a", b"aa"));
    assert!(!activity_ids_ordered(b"aa", b"a"));
    assert!(!activity_ids_ordered(b"aa", b"aa"));
    assert!(activity_ids_ordered("aé".as_bytes(), "a中".as_bytes()));
    assert!(!activity_ids_ordered("a中".as_bytes(), "aé".as_bytes()));
    assert!(activity_ids_ordered(b"abz", b"aca"));
    assert!(!activity_ids_ordered(b"aca", b"abz"));

    let sandbox = RuntimeActivityRecord {
        id: "sandbox".into(),
        metadata_sha256: "a".repeat(64),
        revision: Some(1),
        last_seq: Some(0),
        counters: Default::default(),
        active: false,
    };
    let rows: Vec<_> = (0..512)
        .map(|n| RuntimeActivityRecord {
            id: format!("row-{n:03}"),
            ..sandbox.clone()
        })
        .collect();
    let mut vector = RuntimeActivityVector {
        sandbox_id: SandboxId("sandbox".into()),
        sandbox,
        workspaces: rows.clone(),
        agents: vec![],
        command_orders: vec![],
        commands: rows,
        log_heads: vec![],
        log_tails: vec![],
        desktop_leases: vec![],
    };
    assert_eq!(vector.validate(), Ok(()));
    let invalid = Err(SandboxStoreError::InvalidTransaction(
        "runtime activity coverage is incomplete or changed",
    ));
    vector.workspaces.swap(0, 1);
    assert_eq!(vector.validate(), invalid);
    vector.workspaces.swap(0, 1);
    vector.commands[1].id = vector.commands[0].id.clone();
    assert_eq!(vector.validate(), invalid);
    vector.commands[1].id = "row-001".into();
    let mut extra = vector.commands[0].clone();
    extra.id = "row-512".into();
    vector.commands.push(extra);
    assert_eq!(vector.validate(), invalid);
}

#[test]
fn hierarchy_scope_filters_before_reading_child_counts() {
    use cma_sandbox_domain::sandbox::hierarchy_records::{HierarchyCounts, OwnerSandboxQuery};
    use cma_sandbox_domain::sandbox::hierarchy_selection::{count_hierarchy_child, hierarchy_owner_row_matches};
    use SandboxStatus::{Active, Paused, Retired, Retiring};
    let statuses = [
        SandboxStatus::Provisioning, Active, SandboxStatus::Pausing, Paused,
        SandboxStatus::Reviving, SandboxStatus::Rotating, Retiring, SandboxStatus::Failed, Retired,
    ];
    for expected in statuses {
        for status in statuses {
            for exclude_retired in [false, true] {
                let query = OwnerSandboxQuery {
                    status: Some(expected),
                    exclude_retired,
                    ..OwnerSandboxQuery::default()
                };
                let accepted = status == expected && (!exclude_retired || status != Retired);
                assert_eq!(query.matches_status(status), accepted);
                assert_eq!(
                    hierarchy_owner_row_matches("a", "a", status, Some(expected), exclude_retired),
                    accepted
                );
            }
        }
    }
    let mut query = OwnerSandboxQuery::default();
    assert!(query.matches_status(Retired));
    query.exclude_retired = true;
    assert!(!query.matches_status(Retired));
    assert!(query.matches_status(Retiring));
    query.status = Some(Retired);
    assert!(!query.matches_status(Retired));
    assert!(!query.matches_status(Retiring));
    assert!(hierarchy_owner_row_matches("a", "a", Active, None, true));
    assert_eq!(count_hierarchy_child("a", "a", 0), 1);
    assert_eq!(count_hierarchy_child("a", "A", 2), 2);
    assert_eq!(count_hierarchy_child("a", "a", u64::MAX), u64::MAX);
    assert!(!hierarchy_owner_row_matches("a", "b", Active, None, true));
    assert!(!hierarchy_owner_row_matches("a", "a", Paused, Some(Active), false));
    assert!(hierarchy_owner_row_matches("a", "a", Retired, Some(Retired), false));
    let counts = HierarchyCounts { workspaces: 1, worktrees: 2, agents: 3 };
    assert_eq!(serde_json::to_value(counts).unwrap(), json!({"workspaces": 1, "worktrees": 2, "agents": 3}));
    assert!(serde_json::from_value::<HierarchyCounts>(json!({
        "workspaces": 1, "worktrees": 2, "agents": 3, "extra": 4
    })).is_err());
    let state: MemoryState = MemoryState::default();
    let missing = SandboxId("missing".into());
    assert_eq!(state.hierarchy_counts(&missing), HierarchyCounts::default());
    assert!(state.sandbox_hierarchy(&missing).is_none());
}

#[test]
fn agent_work_claim_carries_the_same_store_error_and_detail() {
    use cma_sandbox_domain::store::{AgentWorkClaimDetail, AgentWorkClaimError, SandboxStoreError};

    let detail = AgentWorkClaimDetail::WorkspaceWaitParentFenceExhausted { revision: 17 };
    let scoped = AgentWorkClaimError::with_detail(SandboxStoreError::SequenceConflict, detail);
    assert!(matches!(scoped.store_error, SandboxStoreError::SequenceConflict));
    assert_eq!(scoped.detail, Some(detail));

    let plain = AgentWorkClaimError::from(SandboxStoreError::Unavailable("fixture".into()));
    assert!(matches!(plain.store_error, SandboxStoreError::Unavailable(text) if text == "fixture"));
    assert_eq!(plain.detail, None);
}

#[test]
fn restart_runtime_prefers_the_exact_qualified_lineage() {
    use cma_sandbox_domain::store::agent_restart::{AgentRestartSource, AgentRuntimeLineage};

    let mut source: AgentRestartSource = serde_json::from_value(json!({
        "conversation_id": "conversation",
        "stop": {
            "agent_id": "agt_fixture",
            "workspace_id": "wsp_fixture",
            "runtime": {
                "sandbox_id": "sbx_stopped",
                "generation": 8,
                "home_identity": "stopped-home",
                "boot_id": "stopped-boot"
            },
            "operation_id": "stop",
            "originating_fence": 5,
            "completed_at": "2026-12-31T00:00:00Z"
        },
        "worktree_revision": 1,
        "workspace_revision": 2,
        "sandbox_revision": 3
    }))
    .unwrap();
    assert!(std::ptr::eq(source.runtime(), &source.stop.runtime));
    assert!(serde_json::to_value(&source).unwrap().get("qualified_runtime").is_none());

    let qualified = AgentRuntimeLineage {
        sandbox_id: SandboxId("sbx_qualified".into()),
        generation: 1,
        home_identity: "qualified-home".into(),
        boot_id: "qualified-boot".into(),
    };
    source.qualified_runtime = Some(qualified.clone());
    assert!(std::ptr::eq(source.runtime(), source.qualified_runtime.as_ref().unwrap()));
    assert_eq!(source.runtime(), &qualified);
    let restored: AgentRestartSource =
        serde_json::from_value(serde_json::to_value(&source).unwrap()).unwrap();
    assert_eq!(restored.runtime(), &qualified);
}

fn sample_agent(owner: &cma_types::SubjectId, now: &str) -> cma_sandbox_domain::agent::Agent {
    use cma_sandbox_domain::agent::{Agent, AgentOrigin, ConversationState};
    use cma_sandbox_domain::agent_work::AgentWorkState;
    use cma_sandbox_domain::profiles::{
        AgentProfileContent, AgentProfileSnapshot, PermissionLevel, ThinkingEffort,
    };
    use cma_sandbox_domain::status::AgentStatus;
    use cma_types::{AgentId, AgentProfileId, WorkspaceId, WorktreeId};

    Agent {
        id: AgentId("agent-b".into()),
        worktree_id: WorktreeId("worktree-1".into()),
        workspace_id: WorkspaceId("workspace-1".into()),
        sandbox_id: SandboxId("sandbox-1".into()),
        owner: owner.clone(),
        creation_key: "creation-1".into(),
        creation_fingerprint: "a".repeat(64),
        profile: AgentProfileSnapshot {
            id: AgentProfileId("profile-1".into()),
            revision: 1,
            digest: "c".repeat(64),
            content: AgentProfileContent {
                isolated_agent: false,
                model: Some("model-a".into()),
                thinking_effort: ThinkingEffort::High,
                permission_level: PermissionLevel::Guarded,
                skills: vec![],
                system_prompt: "Be exact.".into(),
            },
        },
        capabilities: Default::default(),
        status: AgentStatus::Ready,
        conversation: ConversationState {
            observations: Default::default(),
            settings: None,
            preferences: Default::default(),
            managed_guidance_revision: 0,
            conversation_id: None,
            runtime_generation: None,
            last_seq: 0,
            first_message: None,
            active_turn: None,
            turn_timeout: None,
            operation: None,
            queued_messages: vec![],
        },
        work: AgentWorkState::settled(now.into()),
        failure: None,
        title: None,
        created_at: now.into(),
        updated_at: now.into(),
        ready_at: Some(now.into()),
        stopped_at: None,
        requested_stop_reason: None,
        stop_reason: None,
        deleted_at: None,
        origin: AgentOrigin::Manual,
        revision: 1,
    }
}

#[test]
fn agent_lifecycle_rollback_requires_all_runtime_effects_absent() {
    use cma_sandbox_domain::agent::{Agent, AgentOrigin};
    use cma_sandbox_domain::agent_operation::{AgentOperationIntent, AgentOperationRecord};
    use cma_sandbox_domain::agent_skill_records::AgentSkillInstallation;
    use cma_sandbox_domain::agent_work::{AgentCleanupDebt, AgentEffect, AgentWorkReceipt};
    use cma_sandbox_domain::profiles::{SkillRef, SkillSource};
    use cma_sandbox_domain::queued_message::QueuedAgentMessage;
    use cma_types::{SkillId, SubjectId};

    const NOW: &str = "2026-01-01T00:00:00Z";
    let mut original = sample_agent(&SubjectId("owner".into()), NOW);
    original.ready_at = None;
    assert!(!original.has_no_runtime_effects(), "manual");
    original.origin = AgentOrigin::WorkspaceProfile { index: 0 };
    assert!(!original.has_no_runtime_effects(), "workspace profile");
    original.origin = AgentOrigin::Trigger {
        trigger_id: "trigger".into(),
        launch_id: "launch".into(),
    };
    assert!(!original.has_no_runtime_effects(), "trigger");
    original.origin = AgentOrigin::Lifecycle {
        operation_id: "operation".into(),
    };
    assert!(original.has_no_runtime_effects());
    type Effect = (&'static str, fn(&mut Agent));
    let effects: [Effect; 11] = [
        ("work receipt", |agent| agent.work.receipts.push(AgentWorkReceipt {
            effect: AgentEffect::AddWorktree, operation_id: "worktree".into(),
            request_sha256: "a".repeat(64), completed_at: NOW.into(),
        })),
        ("cleanup debt", |agent| agent.work.cleanup_debt.push(AgentCleanupDebt::open(
            "open".into(), "a".repeat(64),
        ))),
        ("resolved empty skills", |agent| agent.work.resolved_skills = Some(Vec::new())),
        ("warm conversation", |agent| agent.work.warm_conversation_id = Some("warm".into())),
        ("live skill", |agent| agent.work.live_skills.push(AgentSkillInstallation::new(SkillRef {
            source: SkillSource::Ornn, id: SkillId("skill".into()), version: None,
        }))),
        ("conversation", |agent| agent.conversation.conversation_id = Some("open".into())),
        ("runtime generation", |agent| agent.conversation.runtime_generation = Some(0)),
        ("active turn", |agent| agent.conversation.active_turn = Some(0)),
        ("conversation operation", |agent| agent.conversation.operation = Some(
            AgentOperationRecord::new(1, 1, 1, AgentOperationIntent::Interrupt, NOW.into()).unwrap(),
        )),
        ("queued message", |agent| agent.conversation.queued_messages.push(
            QueuedAgentMessage::new(1, "hello".into(), NOW.into()).unwrap(),
        )),
        ("ready timestamp", |agent| agent.ready_at = Some(NOW.into())),
    ];
    for (label, populate) in effects {
        let mut changed = original.clone();
        populate(&mut changed);
        assert!(!changed.has_no_runtime_effects(), "{label}");
    }
}

#[test]
fn startup_interruption_keeps_fence_sequence_and_same_fence_identity() {
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
    use cma_sandbox_domain::sandbox::store::memory::agent_lifecycle::startup::interruption::MemoryStartupInterruption;
    use cma_types::SubjectId;

    let mut agent = sample_agent(&SubjectId("owner".into()), "2026-01-01T00:00:00Z");
    let first = ActiveOpLease::successor(
        None, "start".into(), MajorOpKind::StartAgent, "worker".into(), 0,
    )
    .unwrap();
    let interruption = MemoryStartupInterruption {
        operation_id: first.op_id.clone(),
        kind: first.op_kind,
        fence: first.op_fence,
        cutoff_seq: 4,
    };

    agent.conversation.last_seq = 4;
    assert!(!interruption.matches(&agent));
    agent.hydrate_operation_fence(first.op_fence);
    agent.conversation.last_seq = 3;
    assert!(!interruption.matches(&agent));
    agent.conversation.last_seq = 4;
    assert!(interruption.matches(&agent));

    agent.hydrate_operation_lease(Some(first.clone()));
    assert!(interruption.matches(&agent));
    let mut wrong_id = first.clone();
    wrong_id.op_id = "different".into();
    agent.hydrate_operation_lease(Some(wrong_id));
    assert!(!interruption.matches(&agent));
    let mut wrong_kind = first.clone();
    wrong_kind.op_kind = MajorOpKind::RestartAgent;
    agent.hydrate_operation_lease(Some(wrong_kind));
    assert!(!interruption.matches(&agent));
    let successor = ActiveOpLease::successor(
        Some(&first), "next".into(), MajorOpKind::RestartAgent, "worker".into(), 1,
    )
    .unwrap();
    agent.hydrate_operation_lease(Some(successor));
    assert!(interruption.matches(&agent));
}

#[test]
fn worktree_publication_keeps_exact_identity_and_commit() {
    use cma_sandbox_domain::sandbox::store::agent_worktree_validation::{
        validate_worktree_delta, PublicationKind, VersionedWorktree,
    };
    use cma_sandbox_domain::status::WorktreeStatus;
    use cma_sandbox_domain::worktree::Worktree;
    use cma_types::{AgentId, SubjectId, WorkspaceId, WorktreeId};

    let current = Worktree {
        id: WorktreeId("worktree".into()),
        workspace_id: WorkspaceId("workspace".into()),
        sandbox_id: SandboxId("sandbox".into()),
        owner: SubjectId("owner".into()),
        name: "primary".into(),
        path: "/home/cma/primary".into(),
        branch: "agent/topic".into(),
        base_commit: String::new(),
        status: WorktreeStatus::Creating,
        agent_id: Some(AgentId("agent".into())),
        revision: 9,
    };
    let mut bound = VersionedWorktree {
        expected_revision: 9,
        worktree: current.clone(),
    };
    bound.worktree.revision = 10;
    let conflict = Err(SandboxStoreError::Conflict);
    for len in [40, 64] {
        bound.worktree.base_commit = "A".repeat(len);
        assert_eq!(validate_worktree_delta(&current, Some(&bound), PublicationKind::WorkspaceBound), Ok(()));
    }
    let mut wrong = bound.clone();
    wrong.worktree.branch = "agent/other".into();
    assert_eq!(validate_worktree_delta(&current, Some(&wrong), PublicationKind::WorkspaceBound), conflict);
    wrong = bound.clone();
    wrong.worktree.base_commit = "g".repeat(40);
    assert_eq!(validate_worktree_delta(&current, Some(&wrong), PublicationKind::WorkspaceBound), conflict);
    wrong = bound.clone();
    wrong.expected_revision -= 1;
    assert_eq!(validate_worktree_delta(&current, Some(&wrong), PublicationKind::WorkspaceBound), conflict);
    assert_eq!(validate_worktree_delta(&current, None, PublicationKind::WorkspaceBound), conflict);

    let mut failed = VersionedWorktree { expected_revision: 9, worktree: current.clone() };
    failed.worktree.status = WorktreeStatus::Failed;
    failed.worktree.revision = 10;
    assert_eq!(validate_worktree_delta(&current, Some(&failed), PublicationKind::StartupFailure), Ok(()));
    assert_eq!(validate_worktree_delta(&current, None, PublicationKind::StartupFailure), conflict);
    assert_eq!(validate_worktree_delta(&current, None, PublicationKind::Advance), Ok(()));
    assert_eq!(validate_worktree_delta(&current, Some(&failed), PublicationKind::Advance), conflict);

    let exhausted = Worktree { revision: u64::MAX, ..current };
    failed.expected_revision = u64::MAX;
    failed.worktree.revision = 0;
    assert_eq!(validate_worktree_delta(&exhausted, Some(&failed), PublicationKind::StartupFailure), Ok(()));
}

#[test]
fn workspace_ordinary_work_uses_retained_status_and_custody() {
    use cma_runtime_wire::workspace::{WorkspaceRequest, WorkspaceSource as RuntimeSource};
    use cma_sandbox_domain::lease::MajorOpKind;
    use cma_sandbox_domain::profiles::{
        WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot,
    };
    use cma_sandbox_domain::status::WorkspaceStatus;
    use cma_sandbox_domain::workspace::{Workspace, WorkspaceOrigin, WorkspaceSource};
    use cma_sandbox_domain::workspace_prepare_recovery::WorkspacePrepareRecovery;
    use cma_sandbox_domain::workspace_work::{WorkspaceWorkLease, WorkspaceWorkState};
    use cma_types::{SubjectId, WorkspaceId, WorkspaceProfileId};

    let at = "2026-01-01T00:00:00Z";
    let mut workspace = Workspace {
        id: WorkspaceId("workspace".into()),
        sandbox_id: SandboxId("sandbox".into()),
        owner: SubjectId::new("owner"),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId("profile".into()),
            revision: 1,
            digest: "b".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory { name: "project".into() },
                name: "project".into(),
                setup_commands: vec![],
                agent_profiles: vec![],
            },
        },
        name: "project".into(),
        path: "/home/cma/project".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: None,
        status: WorkspaceStatus::Preparing,
        work: WorkspaceWorkState::new(at.into()),
        next_worktree_number: 1,
        created_at: at.into(),
        ready_at: None,
        failed: None,
        removed_at: None,
        revision: 1,
    };
    for (status, expected, prepares) in [
        (WorkspaceStatus::Preparing, Some(MajorOpKind::CreateWorkspace), true),
        (WorkspaceStatus::Removing, Some(MajorOpKind::RemoveWorkspace), false),
        (WorkspaceStatus::Failed, None, false),
        (WorkspaceStatus::Removed, None, false),
        (WorkspaceStatus::Ready, None, false),
    ] {
        workspace.status = status;
        assert_eq!(workspace.operation_kind(), expected);
        assert_eq!(workspace.has_pending_operation(), expected.is_some());
        assert_eq!(workspace.work_is_settled(), expected.is_none());
        assert_eq!(workspace.is_initial_preparation(), prepares);
        assert_eq!(workspace.is_unclaimed_initial_prepare(), prepares);
    }
    workspace.work.lease = Some(WorkspaceWorkLease {
        holder: "owner".into(), fence: 7, expires_at: at.into(),
    });
    assert!(!workspace.work_is_settled());
    workspace.status = WorkspaceStatus::Preparing;
    assert!(workspace.is_initial_preparation());
    assert!(!workspace.is_unclaimed_initial_prepare());

    workspace.work.lease = None;
    workspace.work.next_fence = 0;
    assert!(!workspace.is_unclaimed_initial_prepare());
    workspace.work.next_fence = 1;
    workspace.work.attempts = 1;
    assert!(!workspace.is_unclaimed_initial_prepare());
    workspace.work.attempts = 0;
    workspace.resolved_commit = Some(String::new());
    assert!(!workspace.is_initial_preparation());
    workspace.resolved_commit = None;
    workspace.work.prepare_recovery = Some(Box::new(WorkspacePrepareRecovery {
        binding_sha256: "c".repeat(64),
        original: WorkspaceRequest::new("prepare", "workspace", "project", RuntimeSource::Init),
        attempts: vec![],
    }));
    assert!(!workspace.is_initial_preparation());
    assert!(!workspace.is_unclaimed_initial_prepare());
}

#[test]
fn skill_admission_carries_the_previous_material_and_next_fence() {
    use cma_sandbox_domain::agent_skill_records::{
        admitted_intent, skill_operation_id, AgentSkillInstallStatus, AgentSkillInstallation,
    };
    use cma_sandbox_domain::agent_work::ResolvedAgentSkill;
    use cma_sandbox_domain::profiles::{SkillRef, SkillSource};
    use cma_types::{SkillId, SubjectId};

    let mut agent = sample_agent(&SubjectId("owner".into()), "2026-01-02T03:04:05Z");
    let reference = SkillRef {
        source: SkillSource::Ornn,
        id: SkillId("locale".into()),
        version: Some("v2".into()),
    };
    let previous = ResolvedAgentSkill {
        source: SkillSource::Ornn,
        id: reference.id.clone(),
        name: Some("retained label".into()),
        version: "v1".into(),
        archive_sha256: "c".repeat(64),
    };
    agent.work.next_fence = 11;
    agent.work.resolved_skills = Some(vec![previous.clone()]);
    let first = admitted_intent(&agent, reference.clone());
    assert_eq!(first.reference, reference);
    assert_eq!(first.previous, Some(previous));
    assert_eq!(first.preparation_retries, 0);
    assert_eq!(first.status, AgentSkillInstallStatus::Pending);
    assert_eq!(first.material, None);
    assert_eq!(first.error, None);
    let origin = first.origin.unwrap();
    assert_eq!(origin.originating_fence, 11);
    assert_eq!(origin.operation_id, "install-skill:1");
    assert_eq!(skill_operation_id(127), "install-skill:128");

    let unrelated = SkillRef {
        id: SkillId("other".into()),
        ..reference.clone()
    };
    agent.work.live_skills.push(AgentSkillInstallation::new(unrelated.clone()));
    let second = admitted_intent(&agent, unrelated);
    assert_eq!(second.previous, None);
    let origin = second.origin.unwrap();
    assert_eq!(origin.originating_fence, 11);
    assert_eq!(origin.operation_id, "install-skill:2");
}

#[test]
fn agent_failure_writes_before_revision_overflow() {
    use cma_sandbox_domain::status::AgentStatus;
    use cma_sandbox_domain::typed_failure::TypedFailure;
    use cma_sandbox_domain::SandboxModelError;
    use cma_types::SubjectId;

    let at = "2026-01-02T03:04:05Z";
    let later = "2026-01-02T03:04:06Z";
    let mut agent = sample_agent(&SubjectId("owner".into()), at);
    agent.status = AgentStatus::Starting;
    agent.revision = u64::MAX;
    let invalid = TypedFailure {
        class: "startup".into(),
        detail: " \t".into(),
    };
    let original = agent.clone();
    assert_eq!(
        agent.fail(invalid, later.into()),
        Err(SandboxModelError::invalid_value("agent.failure"))
    );
    assert_eq!(agent, original);

    let failure = TypedFailure {
        class: "startup".into(),
        detail: "failed to start".into(),
    };
    assert_eq!(
        agent.fail(failure.clone(), later.into()),
        Err(SandboxModelError::invalid_value("agent.revision"))
    );
    assert_eq!(agent.status, AgentStatus::Failed);
    assert_eq!(agent.failure, Some(failure));
    assert_eq!(agent.updated_at, later);
    assert_eq!(agent.revision, u64::MAX);
}

#[test]
fn sandbox_work_lease_keeps_every_stored_field_and_refusal() {
    use cma_sandbox_domain::provision::SandboxWorkLease;

    mod original {
        #[derive(Debug, serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        pub(super) struct SandboxWorkLease {
            pub(super) holder: String,
            pub(super) fence: u64,
            pub(super) expires_at: String,
        }
    }

    let stored =
        r#"{"holder":"worker","fence":18446744073709551615,"expires_at":"2026-01-01T00:00:15Z"}"#;
    let original: original::SandboxWorkLease = serde_json::from_str(stored).unwrap();
    let lease: SandboxWorkLease = serde_json::from_str(stored).unwrap();
    assert_eq!(lease.holder, original.holder);
    assert_eq!(lease.fence, original.fence);
    assert_eq!(lease.expires_at, original.expires_at);
    assert_eq!(serde_json::to_string(&lease).unwrap(), stored);
    let positional: SandboxWorkLease =
        serde_json::from_str(r#"["worker",18446744073709551615,"2026-01-01T00:00:15Z"]"#).unwrap();
    assert_eq!(positional, lease);

    for malformed in [
        r#"{"holder":"worker","fence":4,"expires_at":"later","unknown":0}"#,
        r#"{"holder":"worker","holder":"other","fence":4,"expires_at":"later"}"#,
        r#"{"holder":"worker","fence":4}"#,
        r#"{"holder":"worker","fence":-1,"expires_at":"later"}"#,
        r#"["worker",4]"#,
        "42",
    ] {
        assert_eq!(
            serde_json::from_str::<SandboxWorkLease>(malformed)
                .unwrap_err()
                .to_string(),
            serde_json::from_str::<original::SandboxWorkLease>(malformed)
                .unwrap_err()
                .to_string(),
        );
    }
}
