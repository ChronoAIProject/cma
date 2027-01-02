use cma_operation_runner::fenced_timeout::turn_timeout_validation_rules::*;

#[test]
fn stored_text_has_exact_width_and_control_rules() {
    assert!(timeout_identifier(" é", 3));
    assert!(!timeout_identifier(" é", 2));
    assert!(!timeout_identifier("", 256));
    assert!(!timeout_identifier("id\u{85}", 256));
    assert!(timeout_hex("0aF9", 4));
    assert!(!timeout_hex("0aF9", 3));
    assert!(!timeout_hex("été", 5));
}

#[test]
fn binding_needs_exact_prompt_and_all_three_incarnation_fields() {
    let fingerprint = "a".repeat(64);
    let boot = "Ab".repeat(16);
    let mut binding = RetainedTurnBinding {
        agent: "agent",
        command: "command",
        creation_key: "creation",
        creation_fingerprint: &fingerprint,
        boot: &boot,
        conversation: "conversation",
        generation: 1,
        turn: 2,
        operation: 3,
        prompt: "original",
    };
    assert!(retained_turn_binding_valid(&binding, "original"));
    assert!(!retained_turn_binding_valid(&binding, "other"));
    binding.operation = 0;
    assert!(!retained_turn_binding_valid(&binding, "original"));
    let incarnation = ("agent", "creation", "fingerprint");
    assert!(turn_incarnation_matches(incarnation, incarnation));
    for other in [
        ("other", "creation", "fingerprint"),
        ("agent", "other", "fingerprint"),
        ("agent", "creation", "other"),
    ] {
        assert!(!turn_incarnation_matches(incarnation, other));
    }
}

#[test]
fn retained_window_and_terminal_preserve_equality() {
    use RetainedTimeoutDisposition as Disposition;
    assert!(retained_timeout_armed(Disposition::Armed));
    assert!(!retained_timeout_armed(Disposition::Dormant));
    assert!(!retained_timeout_armed(Disposition::Terminal {
        committed_at_ms: 12
    }));
    assert!(matches!(
        retained_approval_window_check(RetainedTimeoutCause::ServiceDeadline, true),
        ApprovalWindowCheck::Invalid
    ));
    assert!(matches!(
        retained_approval_window_check(RetainedTimeoutCause::ApprovalBudget, true),
        ApprovalWindowCheck::Read
    ));
    assert!(matches!(
        retained_approval_window_check(RetainedTimeoutCause::ApprovalBudget, false),
        ApprovalWindowCheck::Skip
    ));
    for cause in [
        RetainedTimeoutCause::ApprovalDenied,
        RetainedTimeoutCause::ApprovalExpired,
        RetainedTimeoutCause::ApprovalDisconnected,
    ] {
        assert!(matches!(
            retained_approval_window_check(cause, true),
            ApprovalWindowCheck::Skip
        ));
    }
    assert!(retained_approval_window_matches(
        (1, 12),
        (Some(1), Some(12)),
        true,
        true
    ));
    assert!(!retained_approval_window_matches(
        (1, 12),
        (Some(1), Some(13)),
        true,
        true
    ));
    assert!(!retained_approval_window_matches(
        (1, 12),
        (None, None),
        true,
        true
    ));
    let mut envelope = RetainedTimeoutEnvelope {
        version: 1,
        uuid_valid: true,
        revision: (1_u64 << 53) - 1,
        waiting_since_ms: 1,
        deadline_at_ms: 12,
        observed_at_ms: 12,
        cause: RetainedTimeoutCause::ServiceDeadline,
        budget_present: false,
        disposition: Disposition::Terminal {
            committed_at_ms: 12,
        },
    };
    assert!(retained_timeout_envelope_valid(&envelope));
    envelope.disposition = Disposition::Terminal {
        committed_at_ms: 11,
    };
    assert!(!retained_timeout_envelope_valid(&envelope));
    envelope.disposition = Disposition::Terminal {
        committed_at_ms: 12,
    };
    envelope.revision += 1;
    assert!(!retained_timeout_envelope_valid(&envelope));
}

#[test]
fn approval_budget_binds_each_original_row() {
    let digest = "a".repeat(64);
    let mut header = RetainedApprovalHeader {
        admitted: 1,
        observed: 12,
        episode_limit: 10,
        cumulative_limit: 20,
        clock_valid_until: 12,
        offset_min: -2_000,
        offset_max: 2_000,
        operations: 1,
    };
    let mut rows = [RetainedApprovalOperation {
        attempt: "attempt",
        provider: "provider",
        authority: &digest,
        row: RetainedApprovalRow {
            operation: "one",
            registered: 1,
            revision: 1,
            receipt: Some(&digest),
            review: Some("review"),
            started: Some(4),
            expires: Some(8),
            ended: Some(8),
            resolution: Some(RetainedApprovalResolution::Approved),
        },
    }];
    assert!(retained_approval_budget_valid(&header, &rows));
    header.offset_max += 1;
    assert!(!retained_approval_budget_valid(&header, &rows));
    header.offset_max -= 1;
    assert!(!retained_approval_budget_valid(&header, &[]));
    assert!(!retained_approval_row_valid(&rows[0].row, 1, 12, &["one"]));
    rows[0].row.ended = Some(9);
    assert!(!retained_approval_budget_valid(&header, &rows));
    for resolution in [
        RetainedApprovalResolution::Denied,
        RetainedApprovalResolution::Expired,
        RetainedApprovalResolution::Disconnected,
    ] {
        rows[0].row.resolution = Some(resolution);
        assert!(retained_approval_budget_valid(&header, &rows));
    }
    rows[0].row.resolution = None;
    assert!(!retained_approval_budget_valid(&header, &rows));
    rows[0].row.resolution = Some(RetainedApprovalResolution::Denied);
    rows[0].provider = "\ninvalid";
    assert!(!retained_approval_budget_valid(&header, &rows));
}

#[test]
fn approval_wait_and_episode_deadline_keep_their_exact_bounds() {
    let rows = [
        RetainedApprovalTiming {
            started: Some(2),
            expires: Some(5),
            ended: Some(5),
            resolved: true,
        },
        RetainedApprovalTiming {
            started: Some(7),
            expires: Some(15),
            ended: None,
            resolved: false,
        },
        RetainedApprovalTiming {
            started: Some(20),
            expires: Some(31),
            ended: Some(25),
            resolved: true,
        },
    ];
    assert_eq!(approval_waiting_since(&rows), Some(7));
    assert_eq!(approval_episode_deadline(&rows, 10), Some(Some(15)));
    assert_eq!(approval_episode_deadline(&rows[..1], 10), Some(None));
    assert_eq!(earliest_approval_limit(Some(15), Some(14)), Some(14));
}

#[test]
fn approval_intervals_preserve_order_and_charge_touching_spans_once() {
    assert_eq!(approval_saturating_time(i64::MAX as i128 + 1), i64::MAX);
    assert_eq!(approval_saturating_time(i64::MIN as i128 - 1), i64::MIN);
    assert_eq!(approval_saturating_time(-19), -19);
    let mut rows = [
        RetainedApprovalTiming {
            started: Some(12),
            expires: Some(20),
            ended: None,
            resolved: false,
        },
        RetainedApprovalTiming {
            started: Some(5),
            expires: Some(15),
            ended: Some(12),
            resolved: true,
        },
        RetainedApprovalTiming {
            started: Some(5),
            expires: Some(10),
            ended: Some(7),
            resolved: true,
        },
        RetainedApprovalTiming {
            started: None,
            expires: None,
            ended: None,
            resolved: false,
        },
    ];
    let ordered = ordered_approval_intervals(&rows);
    assert_eq!(ordered, [(5, 7), (5, 12), (12, i64::MAX)]);
    let union = approval_interval_union(&ordered);
    assert_eq!(union, [(5, i64::MAX)]);
    assert_eq!(approval_budget_exhaustion(&union, 7), Some(12));
    rows[0].ended = Some(13);
    assert_eq!(
        approval_budget_exhaustion(
            &approval_interval_union(&ordered_approval_intervals(&rows)),
            9
        ),
        None
    );
}
