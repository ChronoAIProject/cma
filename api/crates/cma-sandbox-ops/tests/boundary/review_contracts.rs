use cma_sandbox_ops::agent_lifecycle_profiles::display_name;
use cma_sandbox_ops::review_rules::*;

#[test]
fn bound_inspection_rule() {
    let result = bound_inspection(true, true, true, Some(Ok(false)));
    assert!(result == BoundInspection::Replaced);
    let result = bound_inspection(false, true, false, Some(Ok(true)));
    assert!(result == BoundInspection::RuntimeRefused);
    let result = bound_inspection(true, true, true, Some(Ok(true)));
    assert!(result == BoundInspection::Ready);
}

#[test]
fn retained_check_rule() {
    let result = retained_check(true, true, Some((false, true)));
    assert!(result == RecoveryCheck::AuthorityChanged);
    let result = retained_check(true, false, Some((true, true)));
    assert!(result == RecoveryCheck::UnsupportedImage);
    let result = retained_check(true, true, Some((true, true)));
    assert!(result == RecoveryCheck::Ready);
}

#[test]
fn startup_admission_rule() {
    let result = startup_admission(HoldState::Resuming { ready: false });
    assert!(result == StartupAdmission::Hold);
    let result = startup_admission(HoldState::Resuming { ready: true });
    assert!(result == StartupAdmission::Proceed);
    let result = startup_admission(HoldState::Closed {
        decision: StartupAdmission::Probe,
    });
    assert!(result == StartupAdmission::Probe);
}

#[test]
fn keep_hold_entry_rule() {
    let result = keep_hold_entry(true, false, false, true);
    assert!(result);
    let result = keep_hold_entry(true, true, true, false);
    assert!(!result);
    let result = keep_hold_entry(false, true, false, false);
    assert!(result);
}

#[test]
fn permanent_quota_code_rule() {
    let result = permanent_quota_code("billing_not_active");
    assert!(result);
    let result = permanent_quota_code("rate_limit_exceeded");
    assert!(!result);
}

#[test]
fn reserved_generation_rule() {
    let result = reserved_generation(Some(7), true, 8);
    assert!(result == Some(7));
    let result = reserved_generation(None, false, 8);
    assert!(result.is_none());
    let result = reserved_generation(None, true, 8);
    assert!(result == Some(8));
}

#[test]
fn reserved_drift_rule() {
    let result = reserved_drift(true, false);
    assert!(!result);
    let result = reserved_drift(true, true);
    assert!(result);
}

#[test]
fn unpublished_generation_rule() {
    let result = unpublished_generation(1, Some(2), false);
    assert!(result.is_none());
    let result = unpublished_generation(1, Some(2), true);
    assert!(result == Some(2));
    let result = unpublished_generation(1, None, false);
    assert!(result == Some(1));
}

#[test]
fn hydration_decision_rule() {
    let result = hydration_decision(true, true, None);
    assert!(result == Hydration::MissingBoot);
    let result = hydration_decision(false, true, None);
    assert!(result == Hydration::Skip);
    let result = hydration_decision(true, false, None);
    assert!(result == Hydration::Hydrate(None));
}

#[test]
fn observation_action_rule() {
    let result = observation_action(true, ObservationKind::Unsupported, false);
    assert!(result == ObservationAction::OriginalError);
    let result = observation_action(false, ObservationKind::Unsupported, false);
    assert!(result == ObservationAction::Fleet);
    let result = observation_action(false, ObservationKind::Found, false);
    assert!(result == ObservationAction::WrongHandle);
    let result = observation_action(true, ObservationKind::Found, true);
    assert!(result == ObservationAction::Exact);
}

#[test]
fn launch_options_rule() {
    let result = launch_options(Effort::XHigh, false, true);
    assert!(
        result.permission == LaunchPermission::Guarded
            && result.effort == Effort::XHigh
            && result.own_credential
    );
    let result = launch_options(Effort::Minimal, true, false);
    assert!(
        result.permission == LaunchPermission::Autonomous
            && result.effort == Effort::Minimal
            && !result.own_credential
    );
}

#[test]
fn capability_selection_rule() {
    let result = capability_selection((false, false, true, false, false, false));
    assert_eq!(
        result,
        Capabilities {
            conversation: None,
            snapshot: None,
            steer: Some(Capability::Steer),
            interrupt: None,
            usage: None,
            resources: None
        }
    );
    let result = capability_selection((true, true, false, true, true, true));
    assert_eq!(
        result,
        Capabilities {
            conversation: Some(Capability::Conversation),
            snapshot: Some(Capability::Snapshot),
            steer: None,
            interrupt: Some(Capability::Interrupt),
            usage: Some(Capability::Usage),
            resources: Some(Capability::Resources)
        }
    );
}

#[test]
fn sandbox_spec_choices_rule() {
    let result = sandbox_spec_choices(true, false, true);
    assert!(result == (true, false, false));
    let result = sandbox_spec_choices(false, true, false);
    assert!(result == (false, true, true));
}

#[test]
fn recovery_failure_rule() {
    let result = recovery_failure(false, true);
    assert!(result == RecoveryFailure::ProviderEvidenceRefused);
    let result = recovery_failure(false, false);
    assert!(result == RecoveryFailure::AuthorityChanged);
    let result = recovery_failure(true, true);
    assert!(result == RecoveryFailure::EvidenceUnavailable);
}

#[test]
fn reopening_retry_rule() {
    let result = reopening_retry(RecoveryDisposition::AuthorityChanged);
    assert!(!result);
    let result = reopening_retry(RecoveryDisposition::EvidenceUnavailable);
    assert!(result);
}

#[test]
fn startup_provider_failure_rule() {
    let result = startup_provider_failure(ProviderFailure::IdentityConflict);
    assert!(result == Some(StartupFailure::IdentityRefused));
    let result = startup_provider_failure(ProviderFailure::Other);
    assert!(result.is_none());
}

#[test]
fn startup_correlation_rule() {
    let result = startup_correlation("one", "two");
    assert!(!result);
    let result = startup_correlation("one", "one");
    assert!(result);
}

#[test]
fn create_origin_rule() {
    let result = create_origin(CreateOrigin::ExistingWorkspace, "desktop");
    assert!(result.0 == "existing_workspace" && result.1 == "unknown");
    let result = create_origin(CreateOrigin::Lifecycle, "desktop");
    assert!(result.0 == "lifecycle" && result.1 == "desktop");
}

#[test]
fn same_lifecycle_operation_rule() {
    let result = same_lifecycle_operation(Some("a"), Some("b"));
    assert!(!result);
    let result = same_lifecycle_operation(Some("a"), Some("a"));
    assert!(result);
    let result = same_lifecycle_operation(None, None);
    assert!(!result);
}

#[test]
fn profile_names_keep_the_longest_utf8_prefix() {
    for (name, suffix, expected) in [
        ("测".repeat(26), "", "测".repeat(26)),
        ("测".repeat(27), "", "测".repeat(26)),
        ("测".repeat(64), "", "测".repeat(26)),
        ("🦀".repeat(64), "", "🦀".repeat(20)),
        ("a".repeat(80), "", "a".repeat(80)),
        ("a".repeat(81), "", "a".repeat(80)),
        (
            format!("{}é", "测".repeat(26)),
            "",
            format!("{}é", "测".repeat(26)),
        ),
        (
            format!("a{}", "é".repeat(63)),
            "",
            format!("a{}", "é".repeat(39)),
        ),
        (format!("{}测", "a".repeat(79)), "", "a".repeat(79)),
        (format!("{}🦀", "é".repeat(39)), "", "é".repeat(39)),
        (
            "测".repeat(64),
            " workspace",
            format!("{} workspace", "测".repeat(23)),
        ),
        (
            "测".repeat(64),
            " sandbox",
            format!("{} sandbox", "测".repeat(24)),
        ),
        (
            "测".repeat(64),
            " connection",
            format!("{} connection", "测".repeat(23)),
        ),
        (
            format!("{}a🦀", "é".repeat(34)),
            " workspace",
            format!("{}a workspace", "é".repeat(34)),
        ),
        (
            "a".repeat(70),
            " workspace",
            format!("{} workspace", "a".repeat(70)),
        ),
        (
            "a".repeat(71),
            " workspace",
            format!("{} workspace", "a".repeat(70)),
        ),
        ("a".repeat(80), "测", format!("{}测", "a".repeat(77))),
    ] {
        let result = display_name(&name, suffix);
        assert_eq!(result, expected, "{name:?} with suffix {suffix:?}");
        assert!(result.len() <= 80);
    }
    let suffix = "🦀".repeat(20);
    assert_eq!(display_name("unused", &suffix), suffix);
    assert_eq!(display_name("", " sandbox"), " sandbox");
}

#[test]
#[should_panic(expected = "suffix.len() <= PROFILE_NAME_BYTES")]
fn an_oversized_suffix_is_rejected_before_subtraction() {
    display_name("name", &"a".repeat(81));
}

#[test]
fn endpoint_scheme_rule() {
    let result = endpoint_scheme(b"/r", false);
    assert!(result == EndpointScheme::Refuse);
    let result = endpoint_scheme(b"e", false);
    assert!(result == EndpointScheme::AddHttps);
    let result = endpoint_scheme(b"h", true);
    assert!(result == EndpointScheme::Keep);
}

#[test]
fn json_media_rule() {
    let result = json_media(true, ContentType::OtherParameter);
    assert!(!result);
    let result = json_media(true, ContentType::CharsetUtf8);
    assert!(result);
}

#[test]
fn title_response_headers_rule() {
    let result = title_response_headers(1, true, true, false);
    assert!(!result);
    let result = title_response_headers(1, true, false, false);
    assert!(result);
    let result = title_response_headers(2, true, false, false);
    assert!(!result);
}

#[test]
fn model_body_rule() {
    let result = model_body(20 * 1024, 20 * 1024, true);
    assert!(!result);
    let result = model_body(20 * 1024, 20 * 1024, false);
    assert!(result);
}

#[test]
fn title_output_kind_rule() {
    let result = title_output_kind(Some("output_text"), true);
    assert!(!result);
    let result = title_output_kind(Some("output_text"), false);
    assert!(result);
}

#[test]
fn suggestion_shape_rule() {
    let result = suggestion_shape(
        false,
        2,
        Some("assistant"),
        1,
        Some("output_text"),
        Some(4096),
    );
    assert!(!result);
    let result = suggestion_shape(
        false,
        1,
        Some("assistant"),
        1,
        Some("output_text"),
        Some(4096),
    );
    assert!(result);
    let result = suggestion_shape(
        false,
        1,
        Some("assistant"),
        1,
        Some("output_text"),
        Some(4097),
    );
    assert!(!result);
}

#[test]
fn suggestion_usage_rule() {
    let result = suggestion_usage(Some(128), false, Some(32), true);
    assert!(result == (true, false));
    let result = suggestion_usage(Some(129), true, Some(32), true);
    assert!(result == (false, true));
}

#[test]
fn ascii_case_equal_rule() {
    let result = ascii_case_equal(b"j", b"x");
    assert!(!result);
    let result = ascii_case_equal(b"J", b"j");
    assert!(result);
}

#[test]
fn suggestion_item_kind_rule() {
    let result = suggestion_item_kind(Some("reasoning"));
    assert!(result);
    let result = suggestion_item_kind(Some("tool"));
    assert!(!result);
}

#[test]
fn suggestion_headers_rule() {
    let result = suggestion_headers(true, Some("application/json"), false, true);
    assert!(!result);
    let result = suggestion_headers(true, Some("application/json"), false, false);
    assert!(result);
    let result = suggestion_headers(true, Some("text/plain"), false, false);
    assert!(!result);
}

#[test]
fn sign_in_wake_requires_commit_and_preserves_sender_and_subject() {
    use cma_sandbox_ops::sign_in_wake::committed_sign_in_wake;

    let sender = "installed";
    assert_eq!(
        committed_sign_in_wake(true, Some(&sender), "owner"),
        Some((&sender, "owner"))
    );
    assert_eq!(committed_sign_in_wake(false, Some(&sender), "owner"), None);
    assert_eq!(committed_sign_in_wake(true, None::<&str>, "owner"), None);
    assert_eq!(committed_sign_in_wake(false, None::<&str>, "owner"), None);
}

#[test]
fn sign_in_wake_advances_only_a_matching_future_retry() {
    use cma_sandbox_ops::sign_in_wake::retry_after_sign_in;

    let waiting = "waiting_for_connection";
    let credentials = &["cma-credentials"][..];
    let retry = |owner, status, services: &[&str], repository, deadline| {
        retry_after_sign_in(owner, "a", status, services, repository, deadline, 10)
    };
    for (owner, status, services, repository) in [
        ("b", waiting, credentials, false),
        ("a", "cancelled", credentials, false),
        ("a", "running", credentials, false),
        ("a", "succeeded", credentials, false),
        ("a", waiting, credentials, true),
        ("a", waiting, &[], false),
        ("a", waiting, &["api-github"], false),
        ("a", waiting, &["api-github", "cma-credentials"], false),
        ("a", waiting, &["cma-credentials", "api-github"], false),
        ("a", waiting, &["cma-credentials", "cma-credentials"], false),
    ] {
        assert_eq!(
            retry(owner, status, services, repository, Some(30)),
            Some(30)
        );
    }
    for (old, expected) in [
        (None, None),
        (Some(i64::MIN), Some(i64::MIN)),
        (Some(10), Some(10)),
        (Some(11), Some(10)),
        (Some(i64::MAX), Some(10)),
    ] {
        assert_eq!(retry("a", waiting, credentials, false, old), expected);
        assert_eq!(retry("a", waiting, credentials, false, expected), expected);
    }
}
