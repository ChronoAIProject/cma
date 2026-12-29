use cma_trigger::rules::*;

#[path = "launch_service_tests/main.rs"]
mod launch_service_cases;
#[path = "policy_tests.rs"]
mod policy_cases;
#[path = "service_connection_service_tests.rs"]
mod service_connection_cases;
#[path = "trigger_service_tests.rs"]
mod trigger_service_cases;

#[test]
fn explicit_choices_require_ask() {
    assert!(choice_allowed(RepeatPolicy::Ask, RepeatRequest::Resume));
    assert!(choice_allowed(RepeatPolicy::Ask, RepeatRequest::New));
    assert!(choice_allowed(
        RepeatPolicy::AlwaysNew,
        RepeatRequest::Unspecified
    ));
    assert!(!choice_allowed(
        RepeatPolicy::AlwaysNew,
        RepeatRequest::Resume
    ));
    assert!(!choice_allowed(
        RepeatPolicy::ResumeExisting,
        RepeatRequest::New
    ));
}

#[test]
fn repeat_policy_matrix() {
    use RepeatDecision::*;
    let cases = [
        (
            RepeatPolicy::Ask,
            RepeatRequest::Unspecified,
            [ResolveNew, RequireChoice],
        ),
        (RepeatPolicy::Ask, RepeatRequest::Resume, [Refuse, Reuse]),
        (
            RepeatPolicy::Ask,
            RepeatRequest::New,
            [ResolveNew, ResolveNew],
        ),
        (
            RepeatPolicy::ResumeExisting,
            RepeatRequest::Unspecified,
            [ResolveNew, Reuse],
        ),
        (
            RepeatPolicy::ResumeExisting,
            RepeatRequest::Resume,
            [Refuse, Refuse],
        ),
        (
            RepeatPolicy::ResumeExisting,
            RepeatRequest::New,
            [Refuse, Refuse],
        ),
        (
            RepeatPolicy::AlwaysNew,
            RepeatRequest::Unspecified,
            [ResolveNew, ResolveNew],
        ),
        (
            RepeatPolicy::AlwaysNew,
            RepeatRequest::Resume,
            [Refuse, Refuse],
        ),
        (
            RepeatPolicy::AlwaysNew,
            RepeatRequest::New,
            [Refuse, Refuse],
        ),
    ];
    for (policy, request, expected) in cases {
        assert_eq!(repeat_decision(policy, request, false), expected[0]);
        assert_eq!(repeat_decision(policy, request, true), expected[1]);
    }
}

#[test]
fn explicit_landing_consent() {
    assert!(!record_landing_consent(false, false));
    assert!(!record_landing_consent(false, true));
    assert!(record_landing_consent(true, false));
    assert!(!record_landing_consent(true, true));
}

#[test]
fn repeated_consent_refusal_order() {
    use StartConsent::*;
    for publisher_review in [false, true] {
        for acknowledgements in [false, true] {
            assert_eq!(
                start_consent(false, publisher_review, acknowledgements),
                RequireReview
            );
        }
    }
    assert_eq!(
        start_consent(true, true, true),
        RefuseMissingPublisherReview
    );
    assert_eq!(
        start_consent(true, true, false),
        RefuseMissingPublisherReview
    );
    assert_eq!(start_consent(true, false, true), RefuseReplacement);
    assert_eq!(start_consent(true, false, false), UseRecorded);
}

#[test]
fn settled_effect_failure_order() {
    use FailureDisposition::*;
    for retryable in [false, true] {
        for applied in [false, true] {
            assert_eq!(failure_disposition(true, retryable, applied), DeferReady);
        }
    }
    assert_eq!(failure_disposition(false, true, true), DeferApplied);
    assert_eq!(failure_disposition(false, true, false), Retry);
    assert_eq!(failure_disposition(false, false, true), Fail);
    assert_eq!(failure_disposition(false, false, false), Fail);
}

#[test]
fn bounded_exponential_delay() {
    assert_eq!(retry_delay_seconds(5, 0, 900), 5);
    assert_eq!(retry_delay_seconds(5, 1, 900), 10);
    assert_eq!(retry_delay_seconds(5, 7, 900), 640);
    assert_eq!(retry_delay_seconds(5, 8, 900), 900);
    assert_eq!(retry_delay_seconds(1, 30, u64::MAX), 1_073_741_824);
    assert_eq!(retry_delay_seconds(1, 31, u64::MAX), 1_073_741_824);
    assert_eq!(retry_delay_seconds(u64::MAX, 30, 900), 900);
    assert_eq!(retry_delay_seconds(u64::MAX, 30, u64::MAX), u64::MAX);
    assert_eq!(retry_delay_seconds(0, u32::MAX, 900), 0);
    assert_eq!(retry_delay_seconds(5, 8, 0), 0);
}

#[test]
fn frozen_requirement_order() {
    assert!(matching_requirement_ids(&[], &[]));
    assert!(matching_requirement_ids(&["a", "b"], &["a", "b"]));
    assert!(!matching_requirement_ids(&["a", "b"], &["b", "a"]));
    assert!(!matching_requirement_ids(&["a"], &["a", "a"]));
    assert!(!matching_requirement_ids(&["a", "b"], &["a", "a"]));
}

#[test]
fn recorded_agent_effect_precedence() {
    use ResolveAgentAction::*;
    for resolution in [
        AgentResolution::Pending,
        AgentResolution::Reused,
        AgentResolution::Created,
    ] {
        assert_eq!(
            resolve_agent_action(RecordedAgentEffect::CreateAgent, resolution),
            Create
        );
        assert_eq!(
            resolve_agent_action(RecordedAgentEffect::Other, resolution),
            Refuse
        );
    }
    assert_eq!(
        resolve_agent_action(RecordedAgentEffect::Absent, AgentResolution::Pending),
        Create
    );
    assert_eq!(
        resolve_agent_action(RecordedAgentEffect::Absent, AgentResolution::Reused),
        ReadReused
    );
    assert_eq!(
        resolve_agent_action(RecordedAgentEffect::Absent, AgentResolution::Created),
        Refuse
    );
}

#[test]
fn launch_policy_fields() {
    let value = project_launch_policy(true, false, 42);
    assert_eq!(
        value,
        LaunchPolicy {
            enabled: true,
            orchestration_paused: false,
            visitor_launches_per_day: 42
        }
    );
    let value = project_launch_policy(false, true, u32::MAX);
    assert_eq!(
        value,
        LaunchPolicy {
            enabled: false,
            orchestration_paused: true,
            visitor_launches_per_day: u32::MAX
        }
    );
}

#[test]
fn orchestration_pause_precedence() {
    use BoundaryAction::*;
    for (block, expected) in [
        (LaunchBlock::None, Continue),
        (LaunchBlock::Paused, ResumePaused),
        (LaunchBlock::Connection, RefreshConnection),
        (LaunchBlock::Reviving, ReadReviving),
        (LaunchBlock::Recovery, RefuseRecovery),
    ] {
        assert_eq!(boundary_action(true, block), BlockPaused);
        assert_eq!(boundary_action(false, block), expected);
    }
}

#[test]
fn start_requirements_refusal_order() {
    use StartRequirements::*;
    assert_eq!(start_requirements(true, false, false), RefreshMissing);
    assert_eq!(start_requirements(true, true, false), RefreshMissing);
    assert_eq!(start_requirements(true, false, true), RefreshMissing);
    assert_eq!(start_requirements(true, true, true), RefreshMissing);
    assert_eq!(start_requirements(false, false, false), RefuseCorruptReview);
    assert_eq!(start_requirements(false, false, true), RefuseCorruptReview);
    assert_eq!(start_requirements(false, true, false), RefreshTrustMismatch);
    assert_eq!(start_requirements(false, true, true), Continue);
}

#[test]
fn launch_capability_admission() {
    assert!(!launch_authorized(false, false));
    assert!(launch_authorized(true, false));
    assert!(launch_authorized(false, true));
    assert!(launch_authorized(true, true));
}

#[test]
fn exhausted_visitor_limit() {
    assert!(!visitor_allowance_exhausted(2, 3));
    assert!(visitor_allowance_exhausted(3, 3));
    assert!(visitor_allowance_exhausted(4, 3));
    assert!(visitor_allowance_exhausted(0, 0));
}

#[test]
fn frozen_profiles_include_nested_workspaces() {
    assert!(valid_frozen_profile_digests(true, true, true, true));
    assert!(!valid_frozen_profile_digests(false, true, true, true));
    assert!(!valid_frozen_profile_digests(true, false, true, true));
    assert!(!valid_frozen_profile_digests(true, true, false, true));
    assert!(!valid_frozen_profile_digests(true, true, true, false));
}

#[test]
fn service_handoff_request_bounds() {
    assert!(valid_connection_request(true, 128, true, 256, true, 5));
    assert!(!valid_connection_request(true, 129, true, 256, true, 5));
    assert!(!valid_connection_request(true, 128, true, 257, true, 5));
    assert!(!valid_connection_request(false, 1, true, 256, true, 5));
    assert!(!valid_connection_request(true, 128, false, 1, true, 5));
    assert!(!valid_connection_request(true, 128, true, 256, false, 5));
    assert!(!valid_connection_request(true, 128, true, 256, true, 4));
    assert!(!valid_connection_request(true, 128, true, 256, true, 3));
}

#[test]
fn referrer_origin_bounds() {
    assert!(valid_origin_observation(
        512, true, true, false, false, false, true
    ));
    assert!(!valid_origin_observation(
        513, true, true, false, false, false, true
    ));
    assert!(!valid_origin_observation(
        20, false, true, false, false, false, true
    ));
    assert!(!valid_origin_observation(
        20, true, false, false, false, false, true
    ));
    assert!(!valid_origin_observation(
        20, true, true, true, false, false, true
    ));
    assert!(!valid_origin_observation(
        20, true, true, false, true, false, true
    ));
    assert!(!valid_origin_observation(
        20, true, true, false, false, true, true
    ));
    assert!(!valid_origin_observation(
        20, true, true, false, false, false, false
    ));
}

#[test]
fn trust_digest_hex_bytes() {
    assert!(!valid_trust_digest(&[]));
    assert!(valid_trust_digest(&[b'F'; 64]));
    assert!(valid_trust_digest(
        b"a0f9A0F9a0f9A0F9a0f9A0F9a0f9A0F9a0f9A0F9a0f9A0F9a0f9A0F9a0f9A0F9"
    ));
    assert!(!valid_trust_digest(&[b'f'; 63]));
    assert!(!valid_trust_digest(&[b'a'; 65]));
    assert!(!valid_trust_digest(&[b'g'; 64]));
}

#[test]
fn start_acknowledgement_bounds() {
    assert!(valid_start_observation(true, 0, true));
    assert!(valid_start_observation(true, 32, true));
    assert!(!valid_start_observation(true, 33, true));
    assert!(!valid_start_observation(false, 0, true));
    assert!(!valid_start_observation(true, 1, false));
}

#[test]
fn launch_resource_error_values() {
    let retry = LaunchResourceError::retryable("wait", "try later");
    assert_eq!(retry.code, "wait");
    assert_eq!(retry.safe_detail, "try later");
    assert!(retry.retryable);
    assert_eq!(retry.to_string(), "wait: try later");
    let terminal = LaunchResourceError::terminal("refused", "owner limit");
    assert_eq!(terminal.code, "refused");
    assert_eq!(terminal.safe_detail, "owner limit");
    assert!(!terminal.retryable);
    assert_eq!(terminal.to_string(), "refused: owner limit");
}

#[test]
fn placement_counter_overflow_precedence() {
    assert_eq!(
        add_launch_counts(
            LaunchCounts {
                launches: u64::MAX,
                ready: u64::MAX
            },
            LaunchCounts {
                launches: 1,
                ready: 1
            }
        ),
        Err(CountOverflow::Launches)
    );
    assert_eq!(
        add_launch_counts(
            LaunchCounts {
                launches: 0,
                ready: u64::MAX
            },
            LaunchCounts {
                launches: 0,
                ready: 1
            }
        ),
        Err(CountOverflow::ReadyAgents)
    );
    assert_eq!(
        add_launch_counts(
            LaunchCounts {
                launches: 10,
                ready: 3
            },
            LaunchCounts {
                launches: 2,
                ready: 1
            }
        ),
        Ok(LaunchCounts {
            launches: 12,
            ready: 4
        })
    );
    assert_eq!(
        add_launch_counts(
            LaunchCounts {
                launches: u64::MAX - 1,
                ready: u64::MAX - 1
            },
            LaunchCounts {
                launches: 1,
                ready: 1
            }
        ),
        Ok(LaunchCounts {
            launches: u64::MAX,
            ready: u64::MAX
        })
    );
}

#[test]
fn applied_child_effect_is_not_rechecked() {
    assert!(needs_checkpoint_observation(true, false));
    assert!(!needs_checkpoint_observation(true, true));
    assert!(!needs_checkpoint_observation(false, true));
    assert!(!needs_checkpoint_observation(false, false));
}

#[test]
fn pending_workspace_discovery() {
    assert!(should_discover_workspace(true, false, true, true));
    assert!(should_discover_workspace(true, true, false, false));
    assert!(!should_discover_workspace(true, false, true, false));
    assert!(!should_discover_workspace(true, false, false, true));
    assert!(!should_discover_workspace(false, true, true, true));
}

#[test]
fn publisher_erasure_recheck_authority() {
    for code in [
        "sandbox_launch_rejected",
        "workspace_launch_rejected",
        "agent_launch_rejected",
    ] {
        assert!(should_recheck_publisher(code, false));
        assert!(!should_recheck_publisher(code, true));
    }
    assert!(!should_recheck_publisher(
        "launch_dependency_unavailable",
        false
    ));
}

#[test]
fn resource_and_origin_identifier_bounds() {
    assert!(valid_resource_observation(true, 256, 4, false));
    assert!(!valid_resource_observation(true, 4, 4, false));
    assert!(!valid_resource_observation(true, 257, 4, false));
    assert!(!valid_resource_observation(false, 5, 4, false));
    assert!(!valid_resource_observation(true, 5, 4, true));
    assert!(valid_origin_id_observation(true, 128, false));
    assert!(!valid_origin_id_observation(true, 129, false));
    assert!(!valid_origin_id_observation(false, 1, false));
    assert!(!valid_origin_id_observation(true, 1, true));
}

#[test]
fn admission_key_candidates() {
    assert_eq!(
        admission_candidate_choice(None, None),
        AdmissionChoice::Missing
    );
    assert_eq!(
        admission_candidate_choice(Some("agt_first"), None),
        AdmissionChoice::First
    );
    assert_eq!(
        admission_candidate_choice(None, Some("agt_second")),
        AdmissionChoice::Second
    );
    assert_eq!(
        admission_candidate_choice(Some("agt_same"), Some("agt_same")),
        AdmissionChoice::Second
    );
    assert_eq!(
        admission_candidate_choice(Some("agt_first"), Some("agt_second")),
        AdmissionChoice::RefuseDifferent
    );
}

#[test]
fn discovery_page_refusal_precedence() {
    assert_eq!(
        discovery_page(101, 100, false, true, false),
        DiscoveryPage::RefuseBound
    );
    assert_eq!(
        discovery_page(100, 100, false, true, false),
        DiscoveryPage::RefuseOrder
    );
    assert_eq!(
        discovery_page(100, 100, true, true, false),
        DiscoveryPage::RefuseCursor
    );
    assert_eq!(
        discovery_page(100, 100, true, true, true),
        DiscoveryPage::Accept
    );
    assert_eq!(
        discovery_page(0, 100, true, false, false),
        DiscoveryPage::Accept
    );
}

#[test]
fn discovery_newest_rank() {
    assert!(replace_discovery_candidate(None, 0, false));
    assert!(replace_discovery_candidate(Some(12), 12, true));
    assert!(replace_discovery_candidate(Some(12), 13, false));
    assert!(!replace_discovery_candidate(Some(12), 12, false));
    assert!(!replace_discovery_candidate(Some(12), 11, true));
}

#[test]
fn admission_receipt_requires_exact_keys() {
    let valid = [b'a'; 64];
    assert!(valid_admission_receipt(true, true, true, &valid));
    assert!(!valid_admission_receipt(false, true, true, &valid));
    assert!(!valid_admission_receipt(true, false, true, &valid));
    assert!(!valid_admission_receipt(true, true, false, &valid));
    assert!(!valid_admission_receipt(true, true, true, &[b'0'; 63]));
    assert!(!valid_admission_receipt(true, true, true, &[b'A'; 64]));
}

#[test]
fn admission_lineage_requires_its_authority_path() {
    assert!(!valid_admission_lineage(
        true,
        true,
        true,
        Some(false),
        true,
        true
    ));
    assert!(valid_admission_lineage(
        true,
        true,
        true,
        Some(true),
        false,
        false
    ));
    assert!(valid_admission_lineage(true, true, true, None, true, true));
    assert!(!valid_admission_lineage(
        true, true, true, None, false, true
    ));
    assert!(!valid_admission_lineage(
        true, true, true, None, true, false
    ));
    assert!(!valid_admission_lineage(
        false,
        true,
        true,
        Some(true),
        true,
        true
    ));
    assert!(!valid_admission_lineage(
        true,
        false,
        true,
        Some(true),
        true,
        true
    ));
    assert!(!valid_admission_lineage(
        true,
        true,
        false,
        Some(true),
        true,
        true
    ));
}

#[test]
fn handoff_expiry_and_revision_boundaries() {
    assert!(!locally_expired_handoff(9, 10));
    assert!(locally_expired_handoff(10, 10));
    assert!(locally_expired_handoff(11, 10));
    assert_eq!(handoff_update(false, false, u64::MAX), HandoffUpdate::Keep);
    assert_eq!(handoff_update(true, true, u64::MAX), HandoffUpdate::Keep);
    assert_eq!(
        handoff_update(true, false, u64::MAX),
        HandoffUpdate::Overflow
    );
    assert_eq!(
        handoff_update(true, false, u64::MAX - 1),
        HandoffUpdate::Save { revision: u64::MAX }
    );
}

#[test]
fn handoff_replay_service_identity() {
    assert!(same_handoff_service("github", "github"));
    assert!(!same_handoff_service("registry", "github"));
    assert!(!same_handoff_service("github", "GitHub"));
}

#[test]
fn launch_driver_failure_codes_details_and_retry_classes() {
    let cases = [
        (
            DriverFailureKind::DependencyUnavailable,
            "launch_dependency_unavailable",
            "A launch dependency is temporarily unavailable",
            true,
        ),
        (
            DriverFailureKind::ResourceCorrupt,
            "launch_resource_invalid",
            "Stored launch resource data is not usable",
            false,
        ),
        (
            DriverFailureKind::SandboxNotReady,
            "launch_sandbox_not_ready",
            "The Sandbox is not ready for launch creation",
            true,
        ),
        (
            DriverFailureKind::MissingFrozenProfile,
            "frozen_profile_missing",
            "A profile revision required by this launch is unavailable",
            false,
        ),
        (
            DriverFailureKind::ConnectionRefused,
            "service_connection_refused",
            "Service connection status could not be verified",
            false,
        ),
        (
            DriverFailureKind::CredentialSetupRequired,
            "sandbox_credential_setup_required",
            "Sign in to CMA with this same account before starting a new Launch",
            false,
        ),
        (
            DriverFailureKind::GlobalSandboxCapacity,
            "sandbox_capacity_unavailable",
            "Sandbox capacity is temporarily unavailable; the original Launch will retry",
            true,
        ),
        (
            DriverFailureKind::SandboxChanged,
            "sandbox_state_changed",
            "Sandbox state changed while launch work was running",
            true,
        ),
        (
            DriverFailureKind::SandboxLimit,
            "sandbox_limit_reached",
            "Sandbox capacity is unavailable for this launch",
            false,
        ),
        (
            DriverFailureKind::SandboxRejected,
            "sandbox_launch_rejected",
            "Sandbox creation or recovery was rejected",
            false,
        ),
        (
            DriverFailureKind::WorkspaceLimit,
            "workspace_limit_reached",
            "Workspace capacity is unavailable for this launch",
            false,
        ),
        (
            DriverFailureKind::WorkspaceRejected,
            "workspace_launch_rejected",
            "Workspace creation was rejected",
            false,
        ),
        (
            DriverFailureKind::AgentLimit,
            "agent_limit_reached",
            "Agent capacity is unavailable for this launch",
            false,
        ),
        (
            DriverFailureKind::AgentRejected,
            "agent_launch_rejected",
            "Agent creation was rejected",
            false,
        ),
    ];
    for (kind, code, detail, retryable) in cases {
        let failure = driver_failure(kind);
        assert_eq!(
            (failure.code, failure.safe_detail, failure.retryable),
            (code, detail, retryable)
        );
    }
}

#[test]
fn exact_replayed_command_identity() {
    assert!(same_command_fingerprint("0123", "0123"));
    assert!(!same_command_fingerprint("0123", "0124"));
    assert!(!same_command_fingerprint("0123", "012"));
    assert!(!same_command_fingerprint("abcd", "ABCD"));
}

#[test]
fn failed_admission_replay_precedence() {
    assert_eq!(reconcile_failed_admission("original", Ok(Some(42))), Ok(42));
    assert_eq!(
        reconcile_failed_admission("original", Ok::<Option<u64>, _>(None)),
        Err("original")
    );
    assert_eq!(
        reconcile_failed_admission("original", Err::<Option<u64>, _>("lookup")),
        Err("lookup")
    );
}

#[test]
fn prepared_agent_refusal_precedence() {
    use PreparedAgentAction::*;
    assert_eq!(
        prepared_agent_action(false, true, true, true),
        RefuseLineage
    );
    assert_eq!(
        prepared_agent_action(false, false, false, false),
        RefuseLineage
    );
    assert_eq!(prepared_agent_action(true, false, true, true), Skip);
    assert_eq!(prepared_agent_action(true, true, false, true), Skip);
    assert_eq!(prepared_agent_action(true, true, true, false), Skip);
    assert_eq!(
        prepared_agent_action(true, true, true, true),
        ValidateConversation
    );
}

#[test]
fn agent_source_authority_precedence() {
    use AgentSourceAuthority::*;
    assert_eq!(agent_source_authority(false, "alice", "alice"), Forbidden);
    assert_eq!(agent_source_authority(false, "alice", "bob"), Forbidden);
    assert_eq!(agent_source_authority(true, "alice", "bob"), NotFound);
    assert_eq!(agent_source_authority(true, "alice", "alice"), Read);
}

#[test]
fn agent_source_binding_is_exact() {
    let expected = || SourceLaunchIdentity {
        launch_id: "lch_x",
        owner: "alice",
        trigger_id: "trg_x",
    };
    assert!(agent_source_binding(expected(), expected(), None, "agt_x"));
    assert!(agent_source_binding(
        expected(),
        expected(),
        Some("agt_x"),
        "agt_x"
    ));
    assert!(!agent_source_binding(
        expected(),
        expected(),
        Some("agt_y"),
        "agt_x"
    ));
    assert!(!agent_source_binding(
        expected(),
        SourceLaunchIdentity {
            launch_id: "lch_y",
            ..expected()
        },
        None,
        "agt_x"
    ));
    assert!(!agent_source_binding(
        expected(),
        SourceLaunchIdentity {
            owner: "bob",
            ..expected()
        },
        Some("agt_x"),
        "agt_x"
    ));
    assert!(!agent_source_binding(
        expected(),
        SourceLaunchIdentity {
            trigger_id: "trg_y",
            ..expected()
        },
        Some("agt_x"),
        "agt_x"
    ));
}

#[test]
fn launch_hash_namespaces_and_delimiter() {
    let command = launch_hash_parts(LaunchHashDomain::CommandKey, b"key");
    assert_eq!(
        command,
        [
            b"cma.trigger-launch.command-key.v1".as_slice(),
            &[0],
            b"key"
        ]
    );
    let request = launch_hash_parts(LaunchHashDomain::RequestFingerprint, b"{}");
    assert_eq!(
        request,
        [
            b"cma.trigger-launch.request-fingerprint.v1".as_slice(),
            &[0],
            b"{}"
        ]
    );
    let empty = launch_hash_parts(LaunchHashDomain::CommandKey, b"");
    assert_eq!(
        empty,
        [b"cma.trigger-launch.command-key.v1".as_slice(), &[0], b""]
    );
}

#[test]
fn publisher_permission_preserves_refusal() {
    assert_eq!(publisher_permission(false, "forbidden"), Err("forbidden"));
    assert_eq!(publisher_permission(true, "forbidden"), Ok(()));
}

#[test]
fn publisher_standing_preserves_exact_refusal() {
    assert_eq!(
        publisher_standing(Err::<bool, _>("provider detail")),
        Err("publisher standing is unavailable")
    );
    assert_eq!(
        publisher_standing(Ok::<bool, ()>(true)),
        Err("publisher is unavailable")
    );
    assert_eq!(publisher_standing(Ok::<bool, ()>(false)), Ok(()));
}

#[test]
fn handoff_requires_exact_unmet_service() {
    assert!(!has_unmet_requirement("github", &[]));
    assert!(!has_unmet_requirement(
        "github",
        &[("github", false), ("gitlab", true)]
    ));
    assert!(has_unmet_requirement(
        "gitlab",
        &[("github", false), ("gitlab", true)]
    ));
    assert!(!has_unmet_requirement("GitHub", &[("github", true)]));
    assert!(has_unmet_requirement(
        "github",
        &[("github", false), ("github", true)]
    ));
}

#[test]
fn publisher_recheck_preserves_evidence_and_refusals() {
    assert_eq!(
        publisher_retired_refusal(),
        LaunchResourceError {
            code: "trigger_retired",
            safe_detail:
                "The Trigger publisher is unavailable; choose another Trigger to start a new Launch",
            retryable: false
        }
    );
    let original = LaunchResourceError::terminal("original", "original refusal");
    let transient = LaunchResourceError::retryable("temporary", "retry observation");
    let terminal = LaunchResourceError::terminal("unknown", "not usable");
    assert_eq!(
        publisher_recheck_observation(Some(original.clone()), Ok(true)),
        Ok(LaunchResourceError {
            code: "trigger_retired",
            safe_detail:
                "The Trigger publisher is unavailable; choose another Trigger to start a new Launch",
            retryable: false
        })
    );
    assert_eq!(
        publisher_recheck_observation(Some(original.clone()), Ok(false)),
        Ok(original.clone())
    );
    assert_eq!(
        publisher_recheck_observation(None, Ok(false)),
        Err("frozen Trigger revision is unexpectedly missing")
    );
    assert_eq!(
        publisher_recheck_observation(Some(original), Err(transient.clone())),
        Ok(transient)
    );
    assert_eq!(
        publisher_recheck_observation(None, Err(terminal)),
        Err("publisher erasure evidence is not usable")
    );
}

#[test]
fn launch_hierarchy_is_exact() {
    let expected = || LaunchResourceIdentity {
        owner: "alice",
        sandbox: Some("sbx_x"),
        workspace: Some("wks_x"),
        agent: Some("agt_x"),
    };
    assert!(launch_resource_identity_matches(expected(), expected()));
    for wrong in [
        LaunchResourceIdentity {
            owner: "bob",
            ..expected()
        },
        LaunchResourceIdentity {
            sandbox: Some("sbx_y"),
            ..expected()
        },
        LaunchResourceIdentity {
            workspace: None,
            ..expected()
        },
        LaunchResourceIdentity {
            agent: Some("agt_y"),
            ..expected()
        },
    ] {
        assert!(!launch_resource_identity_matches(expected(), wrong));
    }
    assert!(!launch_resource_identity_matches(
        LaunchResourceIdentity {
            agent: None,
            ..expected()
        },
        expected()
    ));
}

#[test]
fn frozen_resource_pin_includes_content_and_revision() {
    let expected = || LaunchProfilePin {
        id: "agp_x",
        revision: 3,
        digest: "digest",
    };
    assert!(frozen_resource_pin_matches(expected(), expected(), true));
    assert!(!frozen_resource_pin_matches(expected(), expected(), false));
    assert!(!frozen_resource_pin_matches(
        expected(),
        LaunchProfilePin {
            id: "agp_y",
            ..expected()
        },
        true
    ));
    assert!(!frozen_resource_pin_matches(
        expected(),
        LaunchProfilePin {
            revision: 4,
            ..expected()
        },
        true
    ));
    assert!(!frozen_resource_pin_matches(
        expected(),
        LaunchProfilePin {
            digest: "different",
            ..expected()
        },
        true
    ));
}

#[test]
fn fence_requires_the_exact_lease_holder() {
    assert_eq!(worker_fence("worker-a", None), None);
    assert_eq!(worker_fence("worker-a", Some(("worker-b", 42))), None);
    assert_eq!(worker_fence("worker-a", Some(("WORKER-A", 42))), None);
    assert_eq!(worker_fence("worker-a", Some(("worker-a", 42))), Some(42));
    assert_eq!(
        worker_fence("worker-a", Some(("worker-a", u64::MAX))),
        Some(u64::MAX)
    );
}

#[test]
fn command_key_validation_precedence() {
    use CreateRequestValidation::*;
    assert_eq!(
        create_request_validation(false, Some("broken-origin")),
        RefuseKey
    );
    assert_eq!(create_request_validation(false, None), RefuseKey);
    assert_eq!(
        create_request_validation(true, Some("https://example.test")),
        ValidateOrigin("https://example.test")
    );
    assert_eq!(create_request_validation(true, None), Accept);
}
