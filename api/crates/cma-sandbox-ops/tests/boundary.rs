use cma_sandbox_ops::rules::*;

#[test]
fn runtime_observation_handle_rule() {
    use cma_sandbox_ops::review_rules::{
        runtime_observation_handle, ObservationAction, RuntimeObservationResult,
    };

    let requested = "agent-sandbox:fixture";
    assert_eq!(
        runtime_observation_handle(
            false,
            requested,
            RuntimeObservationResult::Found("agent-sandbox:fixture-foreign"),
        ),
        ObservationAction::WrongHandle,
    );
    assert_eq!(
        runtime_observation_handle(true, requested, RuntimeObservationResult::Found(requested)),
        ObservationAction::Exact,
    );
    assert_eq!(
        runtime_observation_handle(true, requested, RuntimeObservationResult::MissingPort),
        ObservationAction::Unavailable,
    );
}

#[test]
fn warm_path_rule() {
    let result = classify_runtime_facts(true, false, false, true, Some(7), 7);
    assert!(result == "warm");
}

#[test]
fn create_class_rule() {
    let result = lifecycle_class(Some(true), None);
    assert!(result == "unknown");
}

#[test]
fn settlement_rule() {
    let result = settlement_plan(
        Some("completed"),
        true,
        Some("m"),
        "m",
        Some(100),
        Some(2),
        10,
        2,
    );
    assert!(
        result
            == (SettlementPlan::Settle {
                input: 100,
                output: 2,
                over_limit: true
            })
    );
}

#[test]
fn policy_limits_rule() {
    let result = policy_limits(65_536, 65_536, 7);
    assert!(result == PolicyLimits::OwnerOutOfRange);
}

#[test]
fn pause_grace_rule() {
    let result = automatic_pause_grace(true, Some(10), Some(25), 15);
    assert!(result);
}

#[test]
fn closed_admission_rule() {
    let result = closed_admission("s", "a", None, None, true, true, false);
    assert!(result == ClosedAdmission::Hold);
}

#[test]
fn startup_binding_rule() {
    let result = startup_binding("runtime", Some("boot"), Some(0));
    assert!(result.is_none());
}

#[test]
fn runtime_identity_rule() {
    let result = same_runtime_identity("s", "r", 2, "s", "r", 3);
    assert!(!result);
}

#[test]
fn inspection_header_rule() {
    let result = inspection_header("s", "r", 2, "s", "r", 2, false, "v4", "v4");
    assert!(result == InspectionHeader::AuthorityChanged);
}

#[test]
fn suspension_scope_rule() {
    let result = suspension_scope(false, 1);
    assert!(!result);
}

#[test]
fn recovery_process_rule() {
    let result = recovery_process(1, true, false);
    assert!(result == RecoveryProcess::ChildActivity);
}

#[test]
fn recovery_status_rule() {
    let result = recovery_status_ready(true, true);
    assert!(!result);
}

#[test]
fn control_rule() {
    let result = validate_control(
        ControlRequest {
            operation: "op",
            fence: 7,
        },
        ControlReply {
            operation: "op",
            fence: 6,
        },
        None,
    );
    assert!(result == ControlValidation::OperationMismatch);
}

#[test]
fn stop_receipt_rule() {
    let result = stop_receipt_valid("a", "a", 1);
    assert!(!result);
}

#[test]
fn restart_receipt_rule() {
    let result = restart_receipt_valid("a", "old", "a", "new");
    assert!(!result);
}

#[test]
fn interruption_rule() {
    let result = is_out_of_memory(true, Some(8), Some(9), Some(10));
    assert!(!result);
}

#[test]
fn completion_time_rule() {
    let result = completion_timing(Some(i64::MIN), Some(i64::MAX));
    assert!(result == ("persisted_wall_ms", false, None));
}

#[test]
fn tombstone_rule() {
    let result = tombstone_valid("home", "home", "id", &[114u8]);
    assert!(!result);
}

#[test]
fn history_digest_rule() {
    let result = history_digest_valid(b"");
    assert!(!result);
}

#[test]
fn proof_current_rule() {
    let result = proof_current(1, true, Some("a"), "b");
    assert!(!result);
}

#[test]
fn candidate_expiry_rule() {
    let result = candidate_expired(0, Some("a"), "a", true);
    assert!(!result);
}

#[test]
fn fleet_expiry_rule() {
    let result = fleet_expired(None, true);
    assert!(result);
}

#[test]
fn hold_refresh_rule() {
    let result = hold_refresh_current(true, false);
    assert!(!result);
}

#[test]
fn hold_keep_rule() {
    let result = keep_closed_hold(Some(1), false);
    assert!(result);
}

#[test]
fn probe_lane_rule() {
    let result = directed_probe_lane(1, true, true);
    assert!(result == (false, false));
}

#[test]
fn resume_delay_rule() {
    let result = resume_delay_millis(30_001);
    assert!(result == 1);
}

#[test]
fn contains_bytes_rule() {
    let result = contains_bytes(b"x", b"");
    assert!(!result);
}

#[test]
fn reserve_rule() {
    let result = reserve_request_terms(Some("model"), Some(11), 18);
    assert!(result == Some(("model", 18, 11)));
}

#[test]
fn completed_response_rule() {
    let result = completed_response(Some("completed"), false);
    assert!(!result);
}

#[test]
fn title_budget_respects_the_persisted_limit() {
    use cma_sandbox_ops::title_budget::admit_title;
    use layer2_core::{sandbox::AgentTitleServiceError, StoreError};

    let replies = [
        (Ok(None), Ok(true)),
        (Ok(Some(0)), Ok(false)),
        (Ok(Some(10)), Ok(false)),
        (
            Err(StoreError::Unavailable("fixture".into())),
            Err(AgentTitleServiceError::GenerationUnavailable),
        ),
    ];
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(async {
        let mut calls = 0;
        for (reply, expected) in replies {
            let result = admit_title(|key, per_minute| {
                assert_eq!(key, "background:agent-titles");
                assert_eq!(per_minute, 6);
                calls += 1;
                std::future::ready(reply)
            })
            .await;
            assert_eq!(result, expected);
        }
        assert_eq!(calls, 4);
    });
}

#[test]
fn title_failure_rule() {
    let result = title_failure_permanent(429, false);
    assert!(!result);
}

#[test]
fn body_limit_rule() {
    let result = body_fits(1, 5, 6);
    assert!(result);
}

#[test]
fn got_window_rule() {
    let result = window_found(&[1u8], &[1u8], 0);
    assert!(result);
}

#[test]
fn hold_observation_rule() {
    let result = hold_observation(true, true, true);
    assert!(result == HoldObservation::Stale);
}

#[test]
fn serving_rule() {
    let result = serving_releases_hold(true, false, true);
    assert!(!result);
}

#[test]
fn hold_capacity_rule() {
    let result = hold_has_capacity(128, 128);
    assert!(!result);
}

#[test]
fn probe_token_rule() {
    let result = next_probe_token(u64::MAX);
    assert!(result == (u64::MAX, 0));
}

#[test]
fn release_token_rule() {
    let result = release_probe_token(Some(4), 5);
    assert!(!result);
}

#[test]
fn maintenance_hold_rule() {
    let result = skip_unchanged_maintenance(true, 1, 2, true);
    assert!(!result);
}

#[test]
fn replaced_process_rule() {
    let result = replaced_process_proved(true, None);
    assert!(!result);
}

#[test]
fn retained_observation_rule() {
    let result = retained_observation(None, false, false, 0);
    assert!(result == RetainedObservation::Unknown);
}

#[test]
fn fresh_open_rule() {
    let result = fresh_open_ready(
        true,
        3,
        "boot",
        "home",
        "runtime",
        Some(3),
        Some("old"),
        "home",
        true,
    );
    assert!(!result);
}

#[test]
fn recorded_boot_rule() {
    let result = original_boot_present("old", "new");
    assert!(!result);
}

#[test]
fn requested_prefix_rule() {
    let result = requested_prefix(&[(true, 1u8), (false, 2u8)], false);
    assert!(result == 1);
}

#[test]
fn promoted_visit_rule() {
    let result = visit_promoted(true, 1, 2);
    assert!(!result);
}

#[test]
fn responses_path_rule() {
    let result = responses_path_suffix("/api/v1/proxy/s/chrono-llm");
    assert!(result == "/responses");
}

#[test]
fn refresh_action_rule() {
    let result = refresh_action(None);
    assert!(result == RefreshAction::Remove);
}

#[test]
fn consume_proof_rule() {
    let result = consume_proof_count(2);
    assert!(result == 1);
}

#[test]
fn orphan_phase_rule() {
    let result = Phase::Inventory.is_orphan_scan();
    assert!(!result);
}

#[test]
fn finish_startup_phases_rule() {
    let before = StartupPhaseDurations {
        open_conversation_ms: Some(4),
        open_context_ms: Some(7),
        open_intent_ms: None,
        open_runtime_ms: Some(9),
    };
    let result = finish_startup_phases(before, u128::from(u64::MAX) + 2);
    assert_eq!(result.open_conversation_ms, Some(1));
    assert_eq!(result.open_context_ms, Some(7));
    assert_eq!(result.open_intent_ms, None);
    assert_eq!(result.open_runtime_ms, Some(9));
    let limit = finish_startup_phases(before, u128::from(u64::MAX));
    assert_eq!(limit.open_conversation_ms, Some(u64::MAX));
}

#[test]
fn startup_phase_rule() {
    let result = record_startup_phase(
        StartupPhaseDurations {
            open_conversation_ms: Some(1),
            open_context_ms: Some(2),
            open_intent_ms: Some(3),
            open_runtime_ms: Some(4),
        },
        "open_context",
        5,
    );
    assert!(
        result.open_conversation_ms == Some(1)
            && result.open_context_ms == Some(5)
            && result.open_intent_ms == Some(3)
            && result.open_runtime_ms == Some(4)
    );
}

#[test]
fn skill_step_rule() {
    let result = skill_step(1, 2, true, true, true);
    assert!(
        result
            == (SkillStep::Upgrade {
                current: true,
                retain_receipt: false,
                sequence: 2
            })
    );
}

#[test]
fn model_endpoint_rule() {
    let result = model_endpoint_valid("https", true, true, true, false, false);
    assert!(!result);
}

#[test]
fn suggestion_identity_rule() {
    let result = suggestion_identity_valid(true, 129, true);
    assert!(!result);
}
#[test]
fn completed_and_unknown_runtime_evidence_stays_distinct() {
    use RetainedObservation::*;
    assert_eq!(retained_observation(Some(true), false, false, 0), Running);
    assert_eq!(retained_observation(Some(false), false, false, 0), Unknown);
    assert_eq!(retained_observation(None, true, false, 0), VerifiedStopped);
    assert_eq!(retained_observation(None, true, true, 0), Unknown);
    assert_eq!(retained_observation(None, true, false, 1), Unknown);
    assert!(replaced_process_proved(true, Some(false)));
    assert!(!replaced_process_proved(false, Some(false)));
    assert!(!replaced_process_proved(true, Some(true)));
    assert!(!replaced_process_proved(true, None));
}

#[test]
fn exact_limits_and_reply_authority_have_accept_and_refusal_edges() {
    assert_eq!(
        policy_limits(65_535, 65_535, 1),
        PolicyLimits::Limits {
            owner: 65_535,
            visitor: 65_535,
            retention_seconds: 86_400
        }
    );
    assert_eq!(policy_limits(1, 65_536, 7), PolicyLimits::VisitorOutOfRange);
    assert!(!automatic_pause_grace(true, Some(10), Some(24), 15));
    assert!(automatic_pause_grace(true, Some(10), Some(25), 15));
    assert!(!automatic_pause_grace(false, Some(10), Some(25), 15));
    let request = ControlRequest {
        operation: "op",
        fence: 7,
    };
    let reply = ControlReply {
        operation: "op",
        fence: 7,
    };
    let mut provenance = ControlProvenance {
        origin_fence: 1,
        generation: 2,
        sandbox: "sandbox",
        home: "home",
        boot: "boot",
        workspace: Some("ws"),
    };
    assert_eq!(
        validate_control(request, reply, Some(provenance)),
        ControlValidation::Valid
    );
    provenance.origin_fence = 8;
    assert_eq!(
        validate_control(request, reply, Some(provenance)),
        ControlValidation::InvalidProvenance
    );
    assert!(stop_receipt_valid("agent", "agent", 0));
    assert!(restart_receipt_valid(
        "agent",
        "conversation",
        "agent",
        "conversation"
    ));
    assert!(contains_bytes(b"prefix-needle", b"needle"));
    assert!(!contains_bytes(b"prefix-needle", b"needles"));
}

#[test]
fn startup_hold_permit_allows_only_exact_agent_and_both_due_times() {
    use ClosedAdmission::*;
    assert_eq!(
        closed_admission(
            "sandbox",
            "agent",
            Some(("sandbox", "agent", 4)),
            Some(4),
            false,
            false,
            false
        ),
        Proceed
    );
    assert_eq!(
        closed_admission(
            "sandbox",
            "agent",
            Some(("sandbox", "other", 4)),
            Some(4),
            true,
            true,
            true
        ),
        Hold
    );
    assert_eq!(
        closed_admission("sandbox", "agent", None, None, true, true, true),
        Probe
    );
    assert_eq!(
        closed_admission("sandbox", "agent", None, None, true, false, true),
        Hold
    );
    assert_eq!(next_probe_token(41), (41, 42));
    assert!(release_probe_token(Some(41), 41));
}

#[test]
fn fleet_runtime_scope_rule() {
    use cma_sandbox_ops::runtime_proof_rules::RuntimeProofScope;

    let fleet = RuntimeProofScope::fleet(vec!["a".into(), "a-b".into(), "a".into()]);
    assert!(fleet.protects("a"));
    assert!(fleet.protects("a-b"));
    assert!(!fleet.protects("b"));
    assert_eq!(fleet.candidate(), None);
}

#[test]
fn candidate_runtime_scope_rule() {
    use cma_sandbox_ops::runtime_proof_rules::RuntimeProofScope;

    let present = RuntimeProofScope::for_candidate("fixture".into(), true);
    let absent = RuntimeProofScope::for_candidate("fixture".into(), false);
    assert!(present.protects("fixture"));
    assert!(!absent.protects("fixture"));
    assert!(!present.protects("fixture-other"));
}

#[test]
fn runtime_release_capacity_rule() {
    use cma_sandbox_ops::runtime_proof_rules::RuntimeProofScope;

    assert_eq!(RuntimeProofScope::fleet(Vec::new()).release_capacity(), 32);
    assert_eq!(
        RuntimeProofScope::for_candidate("fixture".into(), false).release_capacity(),
        1
    );
}

#[test]
fn runtime_candidate_identity_rule() {
    use cma_sandbox_ops::runtime_proof_rules::RuntimeProofScope;

    assert_eq!(RuntimeProofScope::fleet(Vec::new()).candidate(), None);
    assert_eq!(
        RuntimeProofScope::for_candidate("fixture".into(), false).candidate(),
        Some("fixture")
    );
}

#[test]
fn runtime_scope_protects_rule() {
    use cma_sandbox_ops::runtime_proof_rules::RuntimeProofScope;

    let scope = RuntimeProofScope::fleet(vec!["sandbox".into()]);
    assert!(scope.protects("sandbox"));
    assert!(!scope.protects("sandbox-extra"));
    assert!(!RuntimeProofScope::fleet(Vec::new()).protects("sandbox"));
}

#[tokio::test(start_paused = true)]
async fn public_fleet_runtime_proof_preserves_capacity_and_exact_deadline() {
    use cma_sandbox_ops::reconciliation_runtime_proof::RuntimeProof;
    use std::time::Duration;
    use tokio::time::Instant;

    let started = Instant::now();
    let mut consumed = RuntimeProof::new(Vec::new(), started);
    for _ in 0..32 {
        assert!(consumed.is_current_for("any-sandbox"));
        consumed.consume();
    }
    assert!(!consumed.is_current_for("any-sandbox"));
    let fresh = RuntimeProof::new(Vec::new(), started);
    tokio::time::advance(Duration::from_millis(4_999)).await;
    assert!(fresh.is_current_for("any-sandbox"));
    tokio::time::advance(Duration::from_millis(1)).await;
    assert!(fresh.fleet_expired());
    assert!(!fresh.is_current_for("any-sandbox"));
}

#[tokio::test(start_paused = true)]
async fn public_runtime_proof_expires_and_cannot_be_reused_for_other_sandbox() {
    use cma_sandbox_ops::reconciliation_runtime_proof::RuntimeProof;
    use std::time::Duration;
    use tokio::time::Instant;
    let mut proof = RuntimeProof::for_candidate("sandbox".into(), true, Instant::now());
    assert!(proof.is_current_for("sandbox"));
    assert!(!proof.fleet_expired());
    assert!(!proof.candidate_expired("sandbox"));
    assert!(proof.protects("sandbox"));
    assert!(!proof.is_current_for("other"));
    tokio::time::advance(Duration::from_secs(5)).await;
    assert!(!proof.is_current_for("sandbox"));
    assert!(proof.candidate_expired("sandbox"));
    assert!(!proof.candidate_expired("other"));
    assert!(!proof.fleet_expired());
    proof.consume();
    assert!(!proof.candidate_expired("sandbox"));
    assert!(!proof.is_current_for("sandbox"));
}

#[tokio::test(start_paused = true)]
async fn public_unheld_startup_cache_does_not_suppress_any_agent() {
    use cma_sandbox_ops::agent_worker::startup_holds::{Admission, StartupHolds};
    use layer2_core::{AgentId, SandboxId};
    let holds = StartupHolds::default();
    let sandbox = SandboxId("sandbox".into());
    let agent = AgentId("agent".into());
    let now = tokio::time::Instant::now();
    assert!(matches!(
        holds.admit_startup(&sandbox, &agent, None, None, now, false),
        Admission::Proceed
    ));
    assert!(holds.discovery(now, 1).excluded.is_empty());
    assert!(!holds.pending());
}

#[path = "../src/policy_tests.rs"]
mod policy_cases;

#[tokio::test]
async fn public_budget_settlement_preserves_counts_and_error_order() {
    use cma_sandbox_ops::model_request_budget::RequestBudgetContext;
    use layer2_core::budget::{
        BudgetError, ModelRequest, RequestBudget, RequestHold, RequestScope, RequestUsage,
    };
    use layer2_core::AgentId;
    use std::sync::{Arc, Mutex};

    struct Budget {
        settled: Mutex<Vec<RequestUsage>>,
        settlement_error: Option<BudgetError>,
    }
    #[async_trait::async_trait]
    impl RequestBudget for Budget {
        async fn reserve_request(
            &self,
            scope: &RequestScope,
            request: &ModelRequest,
        ) -> Result<Option<RequestHold>, BudgetError> {
            assert_eq!(request.model, "fixture-model");
            assert_eq!(request.max_output_tokens, 4);
            assert_eq!(request.input_bytes, 47);
            Ok(Some(RequestHold {
                scope: scope.clone(),
                request: request.clone(),
                input_tokens_bound: 10,
            }))
        }
        async fn settle_request(
            &self,
            _: &RequestHold,
            usage: RequestUsage,
        ) -> Result<(), BudgetError> {
            self.settled.lock().unwrap().push(usage);
            self.settlement_error.map_or(Ok(()), Err)
        }
    }
    for error in [None, Some(BudgetError::OwnerExhausted)] {
        let budget = Arc::new(Budget {
            settled: Mutex::new(Vec::new()),
            settlement_error: error,
        });
        let context = RequestBudgetContext {
            budget: budget.clone(),
            scope: RequestScope {
                agent_id: AgentId("agent".into()),
                turn_sequence: 1,
                request_id: "title".into(),
            },
        };
        let permit = context
            .reserve(br#"{"model":"fixture-model","max_output_tokens":4}"#)
            .await
            .unwrap()
            .unwrap();
        permit.settle(br#"{"status":"completed","model":"other","usage":{"input_tokens":11,"output_tokens":3}}"#).await.unwrap();
        assert!(budget.settled.lock().unwrap().is_empty());
        assert_eq!(permit.settle(br#"{"status":"completed","model":"fixture-model","usage":{"input_tokens":11,"output_tokens":3}}"#).await, Err(error.unwrap_or(BudgetError::Unavailable)));
        assert_eq!(
            *budget.settled.lock().unwrap(),
            [RequestUsage {
                input_tokens: 11,
                output_tokens: 3
            }]
        );
    }
}

#[tokio::test(start_paused = true)]
async fn public_maintenance_cache_retries_or_admits_changed_candidate() {
    use cma_sandbox_ops::agent_worker::reconcile::maintenance::MaintenanceChecks;
    use layer2_core::sandbox::store::AgentConnectionRecoveryCandidate;
    use layer2_core::{AgentId, SandboxId};
    use std::time::Duration;
    let checks = MaintenanceChecks::default();
    let mut candidate = AgentConnectionRecoveryCandidate {
        agent_id: AgentId("agent".into()),
        sandbox_id: SandboxId("sandbox".into()),
        conversation_id: "conversation".into(),
        runtime_generation: 1,
        revision: 1,
        recovery_eligible: true,
        active_work: false,
        managed_guidance_revision: 0,
        managed_context_eligible: true,
    };
    assert!(checks.should_check(&candidate, 1));
    assert!(!checks.should_check(&candidate, 1));
    tokio::time::advance(Duration::from_secs(30)).await;
    assert!(checks.should_check(&candidate, 1));
    candidate.runtime_generation = 2;
    assert!(checks.should_check(&candidate, 1));
    assert!(!checks.should_check(&candidate, 1));
}

#[path = "../src/live_agent_stopper_fixture.rs"]
mod receipt_cases;

#[test]
fn phase_tags_are_exact() {
    use Phase::*;
    let phases = [
        (Inventory, "runtime_inventory"),
        (Authority, "authority"),
        (OrphanInventory, "orphan_inventory"),
        (OrphanAuthority, "orphan_authority"),
        (Runtimes, "runtime_cleanup"),
        (HomeInventory, "home_inventory"),
        (PlatformSpend, "platform_spend"),
        (Policy, "policy"),
        (Candidates, "maintenance_candidates"),
        (Profiles, "profiles"),
        (ManualUpdate, "manual_update"),
        (IdlePause, "idle_pause"),
        (Complete, "complete"),
    ];
    for (phase, tag) in phases {
        assert_eq!(phase.name(), tag);
    }
    assert!(OrphanInventory.is_orphan_scan());
}

#[test]
fn ordered_worker_visits_preserve_store_prefix_and_resume_gap() {
    use cma_sandbox_ops::agent_worker::reconcile::visits::ordered;
    let mut resume = false;
    let page = [(true, 1), (false, 2), (true, 3)];
    let mut first = ordered(page.to_vec(), &mut resume);
    assert_eq!(first.next(), Some((false, 1)));
    assert_eq!(first.next(), Some((true, 3)));
    drop(first);
    assert!(resume);
    assert_eq!(ordered(page.to_vec(), &mut resume).next(), Some((false, 1)));
    // The caller's store cursor, rather than the promoted request, identifies the gap.
    let page = [(false, 2), (true, 3)];
    resume = true;
    assert_eq!(ordered(page.to_vec(), &mut resume).next(), Some((false, 2)));
}

mod skill_cases {
    use cma_sandbox_ops::agent_worker::skill_request;
    use layer2_core::profiles::{
        AgentProfileContent, AgentProfileSnapshot, PermissionLevel, SkillRef, SkillSource,
        ThinkingEffort,
    };
    use layer2_core::sandbox::{
        Agent, AgentOrigin, AgentSkillInstallStatus, AgentSkillInstallation, AgentStatus,
        AgentWorkState, ConversationState, ResolvedAgentSkill,
    };
    use layer2_core::{
        AgentId, AgentProfileId, RuntimeCapabilities, SandboxId, SkillId, SubjectId, WorkspaceId,
        WorktreeId,
    };
    use layer3_adapter::{AgentSkill, AgentSlot};

    pub(super) fn fixture_agent() -> Agent {
        let stamp = "2026-09-05T00:00:00Z";
        Agent {
            id: AgentId("agent".into()),
            worktree_id: WorktreeId("tree".into()),
            workspace_id: WorkspaceId("workspace".into()),
            sandbox_id: SandboxId("sandbox".into()),
            owner: SubjectId("owner".into()),
            creation_key: "fixture-key".into(),
            creation_fingerprint: "a".repeat(64),
            profile: AgentProfileSnapshot {
                id: AgentProfileId("profile".into()),
                revision: 1,
                digest: "b".repeat(64),
                content: AgentProfileContent {
                    isolated_agent: false,
                    model: Some("model".into()),
                    thinking_effort: ThinkingEffort::High,
                    permission_level: PermissionLevel::Autonomous,
                    skills: vec![],
                    system_prompt: "fixture".into(),
                },
            },
            capabilities: RuntimeCapabilities::default(),
            status: AgentStatus::Ready,
            conversation: ConversationState {
                observations: Default::default(),
                settings: None,
                preferences: Default::default(),
                managed_guidance_revision: 0,
                conversation_id: Some("conversation".into()),
                runtime_generation: Some(1),
                last_seq: 1,
                first_message: None,
                active_turn: None,
                turn_timeout: None,
                operation: None,
                queued_messages: vec![],
            },
            work: AgentWorkState::settled(stamp.into()),
            failure: None,
            title: None,
            created_at: stamp.into(),
            updated_at: stamp.into(),
            ready_at: Some(stamp.into()),
            stopped_at: None,
            requested_stop_reason: None,
            stop_reason: None,
            deleted_at: None,
            origin: AgentOrigin::Manual,
            revision: 1,
        }
    }

    #[test]
    fn settings_recovery_refuses_a_changed_pending_operation() {
        use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
        use cma_sandbox_ops::agent_worker::connection_recovery_progress::same_recovery_observation;
        use layer2_core::sandbox::{
            AgentOperationDelivery, AgentOperationFailure, AgentOperationIntent,
            AgentOperationRecord,
        };

        let mut pending = fixture_agent();
        let desired = pending.settings();
        let mut previous = desired.clone();
        previous.permission_mode = PermissionLevel::Guarded;
        pending.conversation.settings = Some(desired.clone());
        pending.conversation.operation = Some(
            AgentOperationRecord::new(
                1,
                1,
                1,
                AgentOperationIntent::UpdateSettings {
                    settings: desired,
                    previous: Some(previous),
                },
                pending.created_at.clone(),
            )
            .unwrap(),
        );

        assert!(same_recovery_observation(&pending, &pending));
        let mut changed = pending.clone();
        changed.conversation.operation.as_mut().unwrap().sequence = 2;
        assert!(!same_recovery_observation(&pending, &changed));

        let mut changed = pending.clone();
        if let AgentOperationIntent::UpdateSettings {
            previous: Some(previous),
            ..
        } = &mut changed.conversation.operation.as_mut().unwrap().intent
        {
            previous.system_prompt = Some("different confirmed prompt".into());
        } else {
            panic!("the fixture records previous settings");
        }
        assert!(!same_recovery_observation(&pending, &changed));

        let mut settled = pending.clone();
        settled.conversation.operation.as_mut().unwrap().state =
            AgentOperationDelivery::ExecutionObserved;
        let mut no_operation = settled.clone();
        no_operation.conversation.operation = None;

        assert!(!same_recovery_observation(&pending, &settled));
        assert!(!same_recovery_observation(&settled, &pending));
        assert!(same_recovery_observation(&settled, &no_operation));

        let mut recovery = pending.clone();
        let record = recovery.conversation.operation.as_mut().unwrap();
        const STAMP: &str = "2026-09-05T00:01:00Z";
        record.state = AgentOperationDelivery::RecoveryRequired;
        record.write_confirmed_at = Some(STAMP.into());
        record.failed_at = Some(STAMP.into());
        record.failure =
            Some(AgentOperationFailure::new("interrupted", "write lost", STAMP).unwrap());
        record.validate().unwrap();
        assert!(same_recovery_observation(&recovery, &recovery));
        assert!(!same_recovery_observation(&pending, &recovery));
        assert!(!same_recovery_observation(&recovery, &pending));

        let mut other_intent = pending.clone();
        other_intent.conversation.operation.as_mut().unwrap().intent =
            AgentOperationIntent::Interrupt;
        assert!(!same_recovery_observation(&other_intent, &pending));
        assert!(!same_recovery_observation(&pending, &other_intent));
        assert!(same_recovery_observation(&other_intent, &no_operation));

        for state in [
            AgentOperationDelivery::WriteConfirmed,
            AgentOperationDelivery::ExecutionObserved,
            AgentOperationDelivery::PreWriteFailed,
            AgentOperationDelivery::RuntimeLost,
        ] {
            let mut nonpending = recovery.clone();
            nonpending.conversation.operation.as_mut().unwrap().state = state;
            assert!(
                same_recovery_observation(&nonpending, &no_operation),
                "{state:?}"
            );
            assert!(
                !same_recovery_observation(&nonpending, &recovery),
                "{state:?}"
            );
            assert!(
                !same_recovery_observation(&recovery, &nonpending),
                "{state:?}"
            );
        }

        type RecordChange = fn(&mut AgentOperationRecord);
        let field_changes: [(&str, RecordChange); 10] = [
            ("sequence", |record| record.sequence += 1),
            ("runtime generation", |record| {
                record.runtime_generation += 1
            }),
            ("turn sequence", |record| record.turn_sequence += 1),
            ("dispatch time", |record| {
                record.dispatch_fenced_at = STAMP.into()
            }),
            ("write confirmation time", |record| {
                record.write_confirmed_at = None
            }),
            ("observation time", |record| {
                record.execution_observed_at = Some(STAMP.into())
            }),
            ("failure time", |record| record.failed_at = None),
            ("failure code", |record| {
                record.failure.as_mut().unwrap().code.push('!')
            }),
            ("failure detail", |record| {
                record.failure.as_mut().unwrap().detail.push('!')
            }),
            ("failure occurrence", |record| {
                record.failure.as_mut().unwrap().occurred_at.push('!')
            }),
        ];
        for (field, change) in field_changes {
            let mut changed = recovery.clone();
            change(changed.conversation.operation.as_mut().unwrap());
            assert!(!same_recovery_observation(&recovery, &changed), "{field}");
        }

        let mut legacy = recovery.clone();
        let AgentOperationIntent::UpdateSettings { previous, .. } =
            &mut legacy.conversation.operation.as_mut().unwrap().intent
        else {
            panic!("the fixture records previous settings");
        };
        *previous = None;
        assert!(same_recovery_observation(&legacy, &legacy));
        assert!(!same_recovery_observation(&legacy, &recovery));
        assert!(!same_recovery_observation(&recovery, &legacy));

        let mut changed = legacy.clone();
        let AgentOperationIntent::UpdateSettings { settings, .. } =
            &mut changed.conversation.operation.as_mut().unwrap().intent
        else {
            panic!("the fixture records desired settings");
        };
        settings.model.push_str("-replacement");
        assert!(!same_recovery_observation(&legacy, &changed));

        let lease =
            ActiveOpLease::successor(None, "turn".into(), MajorOpKind::Turn, "member".into(), 0)
                .unwrap();
        let mut leased = recovery.clone();
        leased.hydrate_operation_lease(Some(lease.clone()));
        assert!(same_recovery_observation(&leased, &leased));
        assert!(!same_recovery_observation(&leased, &recovery));
        let mut different_lease = lease;
        different_lease.op_id = "other-turn".into();
        let mut changed = leased.clone();
        changed.hydrate_operation_lease(Some(different_lease));
        assert!(!same_recovery_observation(&leased, &changed));
    }

    #[test]
    fn reconnect_compares_the_recorded_settings() {
        use cma_sandbox_ops::agent_worker::connection_recovery_progress::same_recovery_observation;

        let mut observed = fixture_agent();
        let mut settings = observed.settings();
        settings.system_prompt = None;
        observed.conversation.settings = Some(settings);
        assert!(same_recovery_observation(&observed, &observed));

        let mut changed = observed.clone();
        changed
            .conversation
            .settings
            .as_mut()
            .unwrap()
            .system_prompt = Some(String::new());
        assert!(!same_recovery_observation(&observed, &changed));

        let mut changed = observed.clone();
        changed
            .conversation
            .settings
            .as_mut()
            .unwrap()
            .permission_mode = PermissionLevel::Guarded;
        assert!(!same_recovery_observation(&observed, &changed));

        let mut changed = observed.clone();
        changed.conversation.settings = None;
        assert!(!same_recovery_observation(&observed, &changed));
    }

    #[test]
    fn reconnect_first_dispatch_qualifies_the_new_record() {
        use cma_sandbox_ops::agent_worker::connection_recovery_progress::same_recovery_observation;
        use layer2_core::sandbox::FirstMessageRecord;

        let observed = fixture_agent();
        let mut queued = observed.clone();
        queued.conversation.first_message =
            Some(FirstMessageRecord::new("origin", "prompt", observed.created_at.clone()).unwrap());
        assert!(same_recovery_observation(&observed, &queued));
        assert!(!same_recovery_observation(&queued, &observed));

        let mut working = queued.clone();
        working.status = AgentStatus::Working;
        assert!(!same_recovery_observation(&observed, &working));

        let mut invalid = queued.clone();
        invalid
            .conversation
            .first_message
            .as_mut()
            .unwrap()
            .payload_sha256 = "different".into();
        assert!(!same_recovery_observation(&observed, &invalid));
        assert!(!same_recovery_observation(&queued, &invalid));
        assert!(same_recovery_observation(&invalid, &invalid));
    }

    #[test]
    fn agent_create_origin_rule() {
        use cma_sandbox_ops::agent_worker::create_completion::{emit, CompletionTiming};
        use std::io::{self, Write};
        use std::sync::{Arc, Mutex};
        use std::time::UNIX_EPOCH;
        use tracing_subscriber::fmt::MakeWriter;

        #[derive(Clone)]
        struct Output(Arc<Mutex<Vec<u8>>>);
        impl Write for Output {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                self.0.lock().unwrap().write(bytes)
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        impl<'a> MakeWriter<'a> for Output {
            type Writer = Self;

            fn make_writer(&'a self) -> Self {
                self.clone()
            }
        }

        let output = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::fmt()
            .json()
            .with_writer(Output(output.clone()))
            .finish();
        let origins = [
            AgentOrigin::Lifecycle {
                operation_id: "operation".into(),
            },
            AgentOrigin::Manual,
            AgentOrigin::WorkspaceProfile { index: 2 },
            AgentOrigin::Trigger {
                trigger_id: "trigger".into(),
                launch_id: "launch".into(),
            },
        ];
        tracing::subscriber::with_default(subscriber, || {
            let mut agent = fixture_agent();
            for origin in origins {
                agent.origin = origin;
                emit(
                    &agent,
                    "ready",
                    "warm",
                    CompletionTiming {
                        admission_ms: None,
                        admitted_desktop: Some(true),
                        admitted_machine_included: Some(false),
                        ready_at: UNIX_EPOCH,
                        publish_ready_ms: 0,
                        startup_phases: None,
                    },
                );
            }
        });
        let captured = output.lock().unwrap();
        let records: Vec<serde_json::Value> = std::str::from_utf8(&captured)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(records.len(), 4);
        for (record, (path, class)) in records.iter().zip([
            ("lifecycle", "desktop"),
            ("existing_workspace", "unknown"),
            ("background", "unknown"),
            ("background", "unknown"),
        ]) {
            assert_eq!(record["fields"]["create_path"], path);
            assert_eq!(record["fields"]["create_class"], class);
        }
    }

    fn material(version: &str, sha: char) -> ResolvedAgentSkill {
        ResolvedAgentSkill {
            source: SkillSource::Ornn,
            id: SkillId("skill".into()),
            name: Some("fixture".into()),
            version: version.into(),
            archive_sha256: sha.to_string().repeat(64),
        }
    }
    fn installation(
        material: ResolvedAgentSkill,
        previous: Option<ResolvedAgentSkill>,
        status: AgentSkillInstallStatus,
    ) -> AgentSkillInstallation {
        AgentSkillInstallation {
            reference: SkillRef {
                source: SkillSource::Ornn,
                id: material.id.clone(),
                version: Some(material.version.clone()),
            },
            origin: None,
            preparation_retries: 0,
            previous,
            status,
            material: Some(material),
            error: None,
        }
    }
    fn skill(version: &str, hash: char, url: &str) -> AgentSkill {
        AgentSkill {
            id: "skill".into(),
            name: Some("fixture".into()),
            version: Some(version.into()),
            archive_sha256: hash.to_string().repeat(64),
            source_url: url.into(),
        }
    }

    #[test]
    fn request_skill() {
        let mut agent = fixture_agent();
        let first = material("1", 'a');
        agent.work.live_skills = vec![
            installation(first.clone(), None, AgentSkillInstallStatus::Installed),
            installation(
                material("2", 'b'),
                Some(first),
                AgentSkillInstallStatus::Pending,
            ),
        ];
        let current = skill("2", 'b', "https://example.test/two");
        let previous = skill("1", 'a', "https://example.test/one");
        let request = skill_request::request(&agent, current.clone(), Some(previous.clone()));
        assert_eq!(request.agent_id, AgentSlot("agent".into()));
        assert_eq!(request.skill, current);
        let upgrade = request
            .upgrade
            .expect("historical installation remains an upgrade");
        assert_eq!(upgrade.sequence, 2);
        assert_eq!(upgrade.previous, previous);
        assert!(upgrade.previous_receipt.is_some());
    }

    #[test]
    fn startup_timing_records_only_observed_phases() {
        use cma_sandbox_ops::agent_worker::startup_timing::StartupTiming;
        let agent = fixture_agent();
        let mut timing = StartupTiming::new(&agent);
        timing.completed("open_context");
        let observed = timing.finish();
        assert!(observed.open_context_ms.is_some());
        assert!(observed.open_conversation_ms.is_some());
        assert!(observed.open_intent_ms.is_none());
        assert!(observed.open_runtime_ms.is_none());
    }
}

#[test]
fn public_model_endpoint_refusals() {
    use cma_auth::SecretValue;
    use cma_sandbox_ops::{suggestions::HttpSuggestionGenerator, titles::HttpAgentTitleGenerator};
    use layer3_adapter::provider::ProviderEndpoint;
    for endpoint in [
        "ftp://example.test",
        "https://user@example.test",
        "https://example.test?query=value",
        "https://example.test#fragment",
    ] {
        assert!(HttpAgentTitleGenerator::new(
            &ProviderEndpoint {
                endpoint: endpoint.into()
            },
            "model"
        )
        .is_none());
        assert!(HttpSuggestionGenerator::new(
            endpoint,
            "model",
            SecretValue::new("fixture-bearer".into()),
            None
        )
        .is_none());
    }
    assert!(HttpAgentTitleGenerator::new(
        &ProviderEndpoint {
            endpoint: "https://example.test".into()
        },
        "model"
    )
    .is_some());
    assert!(HttpSuggestionGenerator::new(
        "https://example.test",
        "model",
        SecretValue::new("fixture-bearer".into()),
        None
    )
    .is_some());
}

#[test]
fn title_connect_timeout_rule() {
    use cma_sandbox_ops::review_rules::title_connect_timeout_nanos;

    assert_eq!(title_connect_timeout_nanos(0), 0);
    assert_eq!(title_connect_timeout_nanos(1_000_000_000), 1_000_000_000);
    assert_eq!(title_connect_timeout_nanos(2_999_999_999), 2_999_999_999);
    assert_eq!(title_connect_timeout_nanos(3_000_000_000), 3_000_000_000);
    assert_eq!(title_connect_timeout_nanos(3_000_000_001), 3_000_000_000);
    assert_eq!(title_connect_timeout_nanos(5_000_000_000), 3_000_000_000);
    assert_eq!(title_connect_timeout_nanos(u128::MAX), 3_000_000_000);
}

#[test]
fn title_client_settings_rule() {
    use cma_sandbox_ops::review_rules::title_client_settings;
    assert_eq!(title_client_settings("fixture", 1, 1), Some("fixture"));
    assert_eq!(title_client_settings("fixture", 0, 1), None);
    assert_eq!(title_client_settings("fixture", 1, 0), None);
    assert_eq!(title_client_settings("", 1, 1), None);
}

#[test]
fn title_request_model_rule() {
    use cma_sandbox_ops::review_rules::title_request_model;
    assert!(title_request_model("fixture", "fixture"));
    assert!(!title_request_model("fixture-2", "fixture"));
    assert!(!title_request_model("", ""));
}

#[test]
fn title_dispatch_time_rule() {
    use cma_sandbox_ops::review_rules::title_dispatch_time;
    assert!(title_dispatch_time(Some(1)));
    assert!(!title_dispatch_time(Some(0)));
    assert!(!title_dispatch_time(None));
}

#[test]
fn suggestion_request_body_rule() {
    let exact = vec![b'x'; 20_480];
    let mut oversized = exact.clone();
    oversized.push(b'x');
    assert!(suggestion_request_body_allowed(
        &exact,
        b"bearer",
        Some(b"proxy")
    ));
    assert!(!suggestion_request_body_allowed(
        &oversized,
        b"bearer",
        Some(b"proxy")
    ));
    assert!(!suggestion_request_body_allowed(
        b"prefix bearer",
        b"bearer",
        Some(b"proxy")
    ));
    assert!(!suggestion_request_body_allowed(
        b"prefix proxy",
        b"bearer",
        Some(b"proxy")
    ));
}

#[test]
fn protected_model_payload_rule() {
    assert!(protected_model_payload(
        b"reflected-bearer",
        b"bearer",
        None
    ));
    assert!(protected_model_payload(
        b"reflected-proxy",
        b"bearer",
        Some(b"proxy")
    ));
    assert!(!protected_model_payload(b"unrelated", b"", Some(b"")));
}

#[test]
fn protected_model_headers_rule() {
    let headers: &[(&[u8], &[u8])] = &[(b"name", b"public"), (b"label", b"proxy")];
    assert!(protected_model_headers(headers, b"bearer", Some(b"proxy")));
    assert!(protected_model_headers(headers, b"label", None));
    assert!(!protected_model_headers(headers, b"bearer", None));
}

#[test]
fn exact_model_success_rule() {
    assert!(!exact_model_success(199));
    assert!(exact_model_success(200));
    assert!(!exact_model_success(201));
}

#[test]
fn title_debug_reports_only_nonsensitive_configuration() {
    use cma_sandbox_ops::titles::HttpAgentTitleGenerator;
    use layer3_adapter::provider::ProviderEndpoint;

    let title = HttpAgentTitleGenerator::new(
        &ProviderEndpoint {
            endpoint: "https://example.test".into(),
        },
        "fixture-model",
    )
    .unwrap()
    .with_proxy_authorization("fixture-sensitive-header")
    .unwrap();
    let debug = format!("{title:?}");
    assert!(debug.contains("HttpAgentTitleGenerator"));
    assert!(debug.contains("endpoint"));
    assert!(debug.contains("fixture-model"));
    assert!(debug.contains("maximum_response_body: 16384"));
    assert!(!debug.contains("fixture-sensitive-header"));
    assert!(!debug.contains("proxy_authorization"));
    assert!(!debug.contains("request_budget"));
}

#[test]
fn telemetry_reports_completed_phase_and_item_count() {
    use cma_sandbox_ops::reconciliation_telemetry::Telemetry;
    use cma_sandbox_ops::worker::provision_timing::ProvisionTiming;
    use std::io::{self, Write};
    use std::sync::{Arc, Mutex};
    use tracing_subscriber::fmt::MakeWriter;

    #[derive(Clone)]
    struct Output(Arc<Mutex<Vec<u8>>>);

    impl Write for Output {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl<'a> MakeWriter<'a> for Output {
        type Writer = Self;
        fn make_writer(&'a self) -> Self {
            self.clone()
        }
    }

    let output = Arc::new(Mutex::new(Vec::new()));
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_writer(Output(output.clone()))
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        let mut telemetry = Telemetry::default();
        {
            let mut attempt = telemetry.attempt();
            attempt.start(Phase::HomeInventory);
            attempt.record(2);
            attempt.finish("complete");
        }
        ProvisionTiming::new().completed("fixture-provision");
    });
    let output = output.lock().unwrap();
    let records = std::str::from_utf8(&output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert!(records.iter().any(|row| {
        row["fields"]["message"] == "sandbox maintenance phase progress"
            && row["fields"]["phase"] == "home_inventory"
            && row["fields"]["items_processed"] == 2
            && row["fields"]["operations"] == 1
    }));
    assert!(records.iter().any(|row| {
        row["fields"]["message"] == "sandbox maintenance sweep completed"
            && row["fields"]["items_processed"] == 2
            && row["fields"]["attempts"] == 1
    }));
    assert!(records.iter().any(|row| {
        row["fields"]["message"] == "Sandbox provision phase completed"
            && row["fields"]["phase"] == "fixture-provision"
    }));
}

#[test]
fn public_profile_runtime_mapping_preserves_agent_options() {
    use cma_sandbox_ops::runtime_mapping::profile_runtime_options;
    use layer2_core::profiles::{
        AgentProfileContent, AgentProvider, ModelAccess, PermissionLevel, SandboxProfileContent,
        ThinkingEffort,
    };
    use layer2_core::AgentId;

    let agent = AgentProfileContent {
        isolated_agent: true,
        model: Some("fixture-model".into()),
        thinking_effort: ThinkingEffort::XHigh,
        permission_level: PermissionLevel::Guarded,
        skills: Vec::new(),
        system_prompt: "fixture".into(),
    };
    let sandbox = SandboxProfileContent {
        cpu_millis: 1000,
        memory_mib: 1024,
        runtime_image: None,
        service_scopes: Vec::new(),
        agent_provider: AgentProvider::default(),
        model_access: ModelAccess::OwnCredentials,
        max_workspaces: 2,
        max_agents_per_workspace: 2,
        workspace_profiles: Vec::new(),
        software_install_commands: Vec::new(),
        environment_variables: Vec::new(),
    };
    let options = profile_runtime_options(
        &agent,
        &sandbox,
        &AgentId("agent-a".into()),
        "/fixture/worktree",
    );
    assert!(options.isolated_agent);
    assert_eq!(options.model.as_deref(), Some("fixture-model"));
    assert_eq!(
        options.reasoning_effort,
        layer3_adapter::ReasoningEffort::XHigh
    );
    assert_eq!(options.permission, layer3_adapter::PermissionLevel::Guarded);
    assert!(options.own_credential);
    assert_eq!(options.working_directory, "/fixture/worktree");
    assert_eq!(options.home_directory, "/home/cma/.cma/agents/agent-a/home");
    assert_eq!(options.slot.0, "agent-a");

    let mut autonomous = agent;
    autonomous.permission_level = PermissionLevel::Autonomous;
    let mut managed = sandbox;
    managed.model_access = ModelAccess::ChronoaiManaged;
    for (profile_effort, expected) in [
        (
            ThinkingEffort::Minimal,
            layer3_adapter::ReasoningEffort::Minimal,
        ),
        (ThinkingEffort::Low, layer3_adapter::ReasoningEffort::Low),
        (
            ThinkingEffort::Medium,
            layer3_adapter::ReasoningEffort::Medium,
        ),
        (ThinkingEffort::High, layer3_adapter::ReasoningEffort::High),
        (
            ThinkingEffort::XHigh,
            layer3_adapter::ReasoningEffort::XHigh,
        ),
    ] {
        autonomous.thinking_effort = profile_effort;
        let options = profile_runtime_options(
            &autonomous,
            &managed,
            &AgentId("agent-a".into()),
            "/fixture/worktree",
        );
        assert_eq!(options.reasoning_effort, expected);
        assert_eq!(
            options.permission,
            layer3_adapter::PermissionLevel::Autonomous
        );
        assert!(!options.own_credential);
    }
}

#[test]
fn public_attachment_refusals_are_distinct() {
    use cma_sandbox_ops::runtime_attachment::needs_fresh_open_inspection;
    use layer3_adapter::AdapterError;
    for (error, reconsider) in [
        (AdapterError::AccessRevoked, true),
        (
            AdapterError::Unavailable("unknown runtime fixture".into()),
            true,
        ),
        (
            AdapterError::Rejected("runtime_mutation_identity: changed".into()),
            true,
        ),
        (AdapterError::Unavailable("unknown runtime ".into()), true),
        (AdapterError::Unavailable("unknown runtime".into()), false),
        (
            AdapterError::Unavailable("prefix unknown runtime x".into()),
            false,
        ),
        (
            AdapterError::Rejected("runtime_mutation_identity:".into()),
            true,
        ),
        (
            AdapterError::Rejected("runtime_mutation_identity".into()),
            false,
        ),
        (AdapterError::Rejected("unknown runtime x".into()), false),
        (
            AdapterError::Unavailable("runtime_mutation_identity: x".into()),
            false,
        ),
        (
            AdapterError::Unavailable("provider timed out".into()),
            false,
        ),
        (AdapterError::Rejected("runtime is stopped".into()), false),
    ] {
        assert_eq!(
            needs_fresh_open_inspection(&Err::<(), _>(error)),
            reconsider
        );
    }
    assert!(!needs_fresh_open_inspection(&Ok(())));
}

#[test]
fn public_capability_mapping_uses_only_advertised_contract_abilities() {
    use cma_sandbox_ops::runtime_mapping::runtime_capabilities;
    use layer2_core::RuntimeCapability;
    use layer3_adapter::AdapterCapabilities;
    let capabilities = runtime_capabilities(AdapterCapabilities {
        conversation: true,
        per_agent_home: true,
        usage: true,
        ..AdapterCapabilities::default()
    });
    assert_eq!(
        capabilities.iter().collect::<Vec<_>>(),
        [RuntimeCapability::Conversation, RuntimeCapability::Usage]
    );
}

#[test]
fn retained_generation_rule() {
    let result = retained_generation(Some(0));
    assert!(result.is_none());
}

#[test]
fn retained_binding_rule() {
    let result = retained_binding_source(true, true);
    assert!(result == RetainedBindingSource::Suspended);
}

#[test]
fn retained_grant_rule() {
    let result = retained_grant(7, 7);
    assert!(!result);
}

#[test]
fn observed_generation_rule() {
    let result = observed_generation("a", "b", 0);
    assert!(result == ObservedGeneration::ForeignSandbox);
}

#[test]
fn hydration_authority_rule() {
    let result = hydration_authority(true, true, "o", "o", true, false, 7, 7);
    assert!(!result);
}

#[test]
fn recovery_read_rule() {
    let result = recovery_read(None, false, 1);
    assert!(result == RecoveryRead::EvidenceUnavailable);
}

#[test]
fn history_identity_rule() {
    let result = history_identities_match(&[("a", "c")], &[("a", "d")], 1);
    assert!(!result);
}

#[test]
fn retained_recovery_rejects_any_inexact_history() {
    let expected = [("agent-a", "conversation-a"), ("agent-b", "conversation-b")];
    assert!(history_identities_match(&expected, &expected, 2));
    assert!(!history_identities_match(&expected, &expected, 3));
    assert!(!history_identities_match(&expected, &expected[..1], 1));
    assert!(!history_identities_match(
        &expected,
        &[("agent-a", "conversation-b"), ("agent-b", "conversation-a")],
        2,
    ));
    assert!(!history_identities_match(
        &expected,
        &[("agent-a", "conversation-a"), ("agent-c", "conversation-b")],
        2,
    ));
    assert!(history_identities_match(&[], &[], 0));
}

#[test]
fn retained_binding_source_preserves_priority_and_generation() {
    assert_eq!(
        retained_binding_source(true, false),
        RetainedBindingSource::Suspended
    );
    assert_eq!(
        retained_binding_source(false, true),
        RetainedBindingSource::Current
    );
    assert_eq!(
        retained_binding_source(false, false),
        RetainedBindingSource::Refused
    );
    assert_eq!(retained_generation(None), None);
    assert_eq!(retained_generation(Some(1)), Some(1));
    assert_eq!(retained_generation(Some(u64::MAX)), Some(u64::MAX));
    assert!(retained_grant(6, 7));
    assert!(!retained_grant(8, 7));
    assert_eq!(
        observed_generation("a", "a", 0),
        ObservedGeneration::InvalidGeneration
    );
    assert_eq!(
        observed_generation("a", "a", 1),
        ObservedGeneration::Exact(1)
    );
    assert_eq!(
        observed_generation("a", "b", 1),
        ObservedGeneration::ForeignSandbox
    );
}

#[test]
fn recovery_reads_history_or_positive_suspension_proof_only() {
    for running in [None, Some(false)] {
        assert_eq!(
            recovery_read(running, false, 0),
            RecoveryRead::VerifySuspension
        );
        assert_eq!(
            recovery_read(running, false, 1),
            RecoveryRead::EvidenceUnavailable
        );
        assert_eq!(
            recovery_read(running, true, 0),
            RecoveryRead::EvidenceUnavailable
        );
    }
    assert_eq!(recovery_read(Some(true), true, 1), RecoveryRead::History);
    assert_eq!(recovery_read(Some(true), false, 0), RecoveryRead::History);
}

#[test]
fn retained_reach_groups_rule() {
    use cma_sandbox_ops::retained_reaches::{retained_reach_groups, RetainedGrant};

    let original = ["base", "same"];
    let prior = ["extra", "same"];
    let exact = ["first-unadmitted"];
    let later = ["later"];
    let grants = [
        RetainedGrant {
            floor: 7,
            services: &exact,
        },
        RetainedGrant {
            floor: 6,
            services: &prior,
        },
        RetainedGrant {
            floor: 8,
            services: &later,
        },
    ];
    let groups = retained_reach_groups(&original, &grants, 7);
    assert_eq!(groups, vec![&original[..], &prior[..]]);
    assert_eq!(
        retained_reach_groups(&original, &grants, 6),
        vec![&original[..]]
    );
    assert_eq!(
        retained_reach_groups(&original, &[], 0),
        vec![&original[..]]
    );
}

#[test]
fn retained_request_image_rule() {
    assert_eq!(retained_request_image(None, "retained"), None);
    assert_eq!(
        retained_request_image(Some("profile"), "retained"),
        Some("retained")
    );
}

#[test]
fn exact_recovery_source_generation_rule() {
    let binding = RuntimeBindingEvidence {
        boot: Some("boot"),
        handle: "runtime",
        version: "image",
        generation: Some(7),
        bound_at: "first",
    };
    assert_eq!(
        exact_recovery_source_generation(8, binding, Some(binding)),
        Some(8)
    );
    assert_eq!(exact_recovery_source_generation(8, binding, None), None);
    assert_eq!(
        exact_recovery_source_generation(
            8,
            binding,
            Some(RuntimeBindingEvidence {
                bound_at: "second",
                ..binding
            })
        ),
        None,
    );
}

#[test]
fn recovery_request_generation_rule() {
    let binding = RuntimeBindingEvidence {
        boot: Some("boot"),
        handle: "runtime",
        version: "image",
        generation: Some(7),
        bound_at: "first",
    };
    assert_eq!(recovery_request_generation(7, None, binding, None), Ok(7));
    assert_eq!(
        recovery_request_generation(7, Some(Err(())), binding, Some(binding)),
        Err(RecoveryGenerationRefusal::InvalidAllocation),
    );
    assert_eq!(
        recovery_request_generation(7, Some(Ok(8)), binding, Some(binding)),
        Ok(8),
    );
    assert_eq!(
        recovery_request_generation(
            7,
            Some(Ok(8)),
            binding,
            Some(RuntimeBindingEvidence {
                bound_at: "second",
                ..binding
            }),
        ),
        Err(RecoveryGenerationRefusal::ForeignSource),
    );
}

#[test]
fn recovery_request_keeps_original_generation_and_refuses_invalid_saved_state() {
    use cma_sandbox_ops::runtime_attachment::recovery_runtime_request;
    use layer2_core::sandbox::{
        SandboxRotationIdentity, SandboxUnpublishedRecoveryProof, SandboxUnpublishedRecoveryState,
    };
    use layer3_adapter::AdapterError;

    let (mut sandbox, _) = runtime_authority_fixture();
    let binding = sandbox.runtime.as_ref().unwrap().clone();
    let original = recovery_runtime_request(&sandbox, &binding, "deployment").unwrap();
    assert_eq!(original.generation, 1);

    sandbox.lifecycle.unpublished_recovery = Some(Box::new(SandboxUnpublishedRecoveryState {
        operation_id: "saved-recovery".into(),
        admitted_at: sandbox.updated_at.clone(),
        identity: SandboxRotationIdentity {
            sandbox_id: sandbox.id.clone(),
            owner: sandbox.owner.clone(),
            profile_id: sandbox.profile.id.clone(),
            profile_revision: sandbox.profile.revision,
            profile_digest: sandbox.profile.digest.clone(),
            agents: vec![],
        },
        reserved_predecessor: None,
        proof: Box::new(SandboxUnpublishedRecoveryProof {
            sandbox_id: sandbox.id.clone(),
            runtime_id: binding.runtime_id.clone(),
            runtime_generation: 1,
            reserved_provision: None,
            observed_provision_generation: Some(2),
            home_identity: "saved-home".into(),
            boot_id: binding.boot_id.clone(),
            runtime_process_absent: false,
            requires_native_quiescence: true,
            provider_plan: serde_json::Value::Null,
            provider_plan_sha256: "0".repeat(64),
            conversations: vec![],
        }),
        quiescence: None,
    }));
    assert!(matches!(
        recovery_runtime_request(&sandbox, &binding, "deployment"),
        Err(AdapterError::Rejected(message)) if message == "admitted recovery allocation changed"
    ));
}

#[test]
fn reserved_recovery_image_rule() {
    assert!(reserved_recovery_image_matches(None, "retained"));
    assert!(reserved_recovery_image_matches(
        Some("retained"),
        "retained"
    ));
    assert!(!reserved_recovery_image_matches(
        Some("retained-new"),
        "retained"
    ));
}

#[test]
fn recovery_history_digests_rule() {
    let good = [b'a'; 64];
    let uppercase = [b'A'; 64];
    assert!(recovery_history_digests(&[]));
    assert!(recovery_history_digests(&[&good, &good]));
    assert!(!recovery_history_digests(&[&good, &uppercase]));
    assert!(!recovery_history_digests(&[&good, &good[..63]]));
}

#[test]
fn recovery_plan_digest_rule() {
    assert!(recovery_plan_digest("digest-a", "digest-a"));
    assert!(!recovery_plan_digest("digest-a", "digest-A"));
    assert!(!recovery_plan_digest("digest-a", "digest-a-extra"));
}

#[test]
fn retained_proof_publication_rule() {
    assert!(!retained_proof_publication(false));
    assert!(retained_proof_publication(true));
}

#[test]
fn unchanged_recovery_inspection_rule() {
    use RecoveryInspectionField::*;

    let before = [
        Text("sandbox"),
        Counter(4),
        Text("boot"),
        Flag(true),
        Absent,
    ];
    assert!(unchanged_recovery_inspection(&before, &before));
    let after = [
        Text("sandbox"),
        Counter(4),
        Text("boot"),
        Flag(true),
        Text(""),
    ];
    assert!(!unchanged_recovery_inspection(&before, &after));
    let after = [
        Text("sandbox"),
        Counter(4),
        Text("another-boot"),
        Flag(true),
        Absent,
    ];
    assert!(!unchanged_recovery_inspection(&before, &after));
    assert!(!unchanged_recovery_inspection(&before, &before[..4]));
}

#[test]
fn retained_live_agents_rule() {
    use layer2_core::sandbox::AgentStatus::{
        Deleted, Failed, Paused, Ready, Restarting, Starting, Stopping, WaitingApproval, Working,
    };

    let live = [
        Paused,
        Starting,
        Failed,
        Ready,
        WaitingApproval,
        Working,
        Stopping,
    ]
    .map(|status| status.is_live());
    assert_eq!(retained_live_agents(&live), vec![0, 1, 3, 4, 5]);

    let none_live = [Stopping, Restarting, Deleted].map(|status| status.is_live());
    assert!(retained_live_agents(&none_live).is_empty());
}

#[test]
fn retained_binding_exact_rule() {
    let binding = RuntimeBindingEvidence {
        boot: Some("boot"),
        handle: "runtime",
        version: "image",
        generation: Some(1),
        bound_at: "first",
    };
    assert!(retained_binding_exact(Some(binding), Some(binding)));
    assert!(!retained_binding_exact(
        Some(binding),
        Some(RuntimeBindingEvidence {
            bound_at: "second",
            ..binding
        }),
    ));
    assert!(!retained_binding_exact(
        Some(binding),
        Some(RuntimeBindingEvidence {
            boot: None,
            ..binding
        }),
    ));
    assert!(!retained_binding_exact(Some(binding), None));
}

#[test]
fn exact_retained_binding_source_rule() {
    let binding = RuntimeBindingEvidence {
        boot: Some("boot"),
        handle: "runtime",
        version: "image",
        generation: Some(1),
        bound_at: "first",
    };
    let foreign = RuntimeBindingEvidence {
        version: "wrong-image",
        ..binding
    };
    assert_eq!(
        exact_retained_binding_source(binding, Some(binding), Some(binding)),
        RetainedBindingSource::Suspended,
    );
    assert_eq!(
        exact_retained_binding_source(binding, Some(foreign), Some(binding)),
        RetainedBindingSource::Current,
    );
    assert_eq!(
        exact_retained_binding_source(binding, Some(foreign), None),
        RetainedBindingSource::Refused,
    );
}

#[test]
fn runtime_authority_fields_rule() {
    use cma_sandbox_ops::runtime_authority_rules::{
        runtime_authority_fields_match, AuthorityField::*,
    };
    assert!(runtime_authority_fields_match(
        &[Present, Count(0)],
        &[Present, Count(0)]
    ));
    assert!(!runtime_authority_fields_match(
        &[Absent],
        &[Present, Count(0)]
    ));
    assert!(!runtime_authority_fields_match(&[Number(2)], &[Number(3)]));
    assert!(!runtime_authority_fields_match(&[Signed(2)], &[Text("2")]));
}

#[test]
fn exact_hydration_authority_rule() {
    use cma_sandbox_ops::runtime_authority_rules::{
        exact_hydration_authority, AuthorityField::*, RuntimeAuthority,
    };
    let current = RuntimeAuthority {
        status: "active",
        owner: "owner",
        runtime: None,
        home: &[Absent],
        high_water: 7,
    };
    assert!(exact_hydration_authority(current, current));
    assert!(!exact_hydration_authority(
        current,
        RuntimeAuthority {
            home: &[Present],
            ..current
        }
    ));
    assert!(!exact_hydration_authority(
        current,
        RuntimeAuthority {
            status: "reviving",
            ..current
        }
    ));
    assert!(!exact_hydration_authority(
        current,
        RuntimeAuthority {
            high_water: 8,
            ..current
        }
    ));
}

#[test]
fn exact_reserved_recovery_rule() {
    use cma_sandbox_ops::runtime_authority_rules::{exact_reserved_recovery, AuthorityField::*};
    let current = [Number(3), Text("home")];
    let changed = [Number(4), Text("home")];
    assert!(exact_reserved_recovery(
        &current,
        &current,
        Some("image"),
        "image"
    ));
    assert!(!exact_reserved_recovery(
        &current,
        &current,
        Some("different"),
        "image"
    ));
    assert!(!exact_reserved_recovery(&current, &changed, None, "image"));
}

#[test]
fn hydration_requires_every_authority_field() {
    assert!(hydration_authority(true, true, "o", "o", true, true, 7, 7));
    assert!(!hydration_authority(
        false, true, "o", "o", true, true, 7, 7
    ));
    assert!(!hydration_authority(
        true, false, "o", "o", true, true, 7, 7
    ));
    assert!(!hydration_authority(true, true, "x", "o", true, true, 7, 7));
    assert!(!hydration_authority(
        true, true, "o", "o", false, true, 7, 7
    ));
    assert!(!hydration_authority(
        true, true, "o", "o", true, false, 7, 7
    ));
    assert!(!hydration_authority(true, true, "o", "o", true, true, 8, 7));
}

#[test]
fn byte_prefix_rule() {
    assert!(!byte_prefix(b"runtime", b"runtime:"));
    assert!(byte_prefix(b"runtime:", b"runtime:"));
    assert!(byte_prefix(b"runtime: unavailable", b"runtime:"));
    assert!(byte_prefix(b"", b""));
    assert!(!byte_prefix(b"a runtime:", b"runtime:"));
}

#[test]
fn fresh_open_recheck_rule() {
    assert!(!fresh_open_recheck(FreshOpenFailure::Rejected(
        b"unknown runtime s"
    )));
    assert!(fresh_open_recheck(FreshOpenFailure::Unavailable(
        b"unknown runtime s"
    )));
    assert!(fresh_open_recheck(FreshOpenFailure::AccessRevoked));
    assert!(!fresh_open_recheck(FreshOpenFailure::Other));
}

#[test]
fn bound_process_rule() {
    use BoundProcessVerdict::*;
    for (home_required, evidence, expected) in [
        (false, None, Ready),
        (false, Some(Err(())), Ready),
        (true, None, MissingStatus),
        (true, Some(Err(())), InvalidIdentity),
        (true, Some(Ok(false)), Replaced),
        (true, Some(Ok(true)), Ready),
    ] {
        assert_eq!(bound_process_verdict(home_required, evidence), expected);
    }
}

#[test]
fn retained_journal_rule() {
    assert_eq!(
        retained_journal_policy(Some("foreign"), "retained", true),
        None
    );
    assert_eq!(retained_journal_policy(None, "retained", true), None);
    assert_eq!(
        retained_journal_policy(Some("retained"), "retained", false),
        Some(false)
    );
    assert_eq!(
        retained_journal_policy(Some("retained"), "retained", true),
        Some(true)
    );
}

#[test]
fn retained_pool_image_rule() {
    assert_eq!(retained_pool_image("original", Some("bound")), "bound");
    assert_eq!(retained_pool_image("original", None), "original");
}

fn runtime_authority_fixture() -> (layer2_core::sandbox::Sandbox, layer3_adapter::RuntimeStatus) {
    use layer2_core::profiles::{
        AgentProvider, ModelAccess, SandboxProfileContent, SandboxProfileSnapshot,
    };
    use layer2_core::sandbox::{
        RuntimeBinding, Sandbox, SandboxCredentialAuthority, SandboxCredentialState, SandboxHome,
        SandboxLimits, SandboxOrigin, SandboxSignInState, SandboxStatus, SandboxWorkState,
    };
    use layer2_core::{SandboxId, SandboxProfileId, SubjectId};
    use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt, RuntimeStatus};

    const NOW: &str = "2026-09-05T00:00:00Z";
    let id = SandboxId("sbx_authority".into());
    let mut home = SandboxHome::reserve(
        &id,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "storage".into(),
            capacity_gib: 64,
            template_name: "seed".into(),
            template_generation: "seed-original".into(),
        },
    )
    .unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "original-home".into(),
        storage_generation: "original-volume".into(),
    })
    .unwrap();
    let status = RuntimeStatus {
        agent_filesystem: false,
        agent_attachment_upload: false,
        agent_skill_install: false,
        agent_skill_upgrade: false,
        agent_model_catalog: false,
        agent_browser: false,
        exact_github_credential_route: false,
        github_repository_scope: false,
        sandbox_id: id.to_string(),
        generation: 1,
        home_identity: home.attachment().unwrap().identity().unwrap(),
        boot_id: "a".repeat(32),
        installation_ready: true,
        credential_ready: true,
        restore_pending: false,
        agent_processes: 1,
        owner_watermark: None,
    };
    let mut sandbox = Sandbox {
        id,
        owner: SubjectId("owner".into()),
        name: "authority".into(),
        origin: SandboxOrigin::Manual,
        profile: SandboxProfileSnapshot {
            id: SandboxProfileId("sbp_authority".into()),
            revision: 3,
            digest: "a".repeat(64),
            always_on: None,
            content: SandboxProfileContent {
                runtime_image: None,
                cpu_millis: 1_000,
                memory_mib: 2_048,
                service_scopes: vec![],
                agent_provider: AgentProvider::default(),
                model_access: ModelAccess::ChronoaiManaged,
                max_workspaces: 4,
                max_agents_per_workspace: 4,
                workspace_profiles: vec![],
                software_install_commands: vec![],
                environment_variables: vec![],
            },
        },
        status: SandboxStatus::Active,
        failure: None,
        runtime: Some(RuntimeBinding {
            boot_id: Some(status.boot_id.clone()),
            runtime_id: "runtime-old".into(),
            runtime_version: "image-v1".into(),
            provision_generation: Some(1),
            bound_at: NOW.into(),
        }),
        credential: SandboxCredentialState {
            source: Default::default(),
            service_grants: vec![],
            service_scope: None,
            reaches: vec![],
            key_generation: 1,
            delivered: true,
            current: Some(SandboxCredentialAuthority {
                generation: 1,
                provider_key_id: "provider-key".into(),
                provider_state_version: 1,
                issued_at: NOW.into(),
                expires_at: "2026-09-06T00:00:00Z".into(),
                grant_fingerprint: "b".repeat(64),
            }),
            pending: None,
            revoke_debt: vec![],
            sign_in: SandboxSignInState::NotRequired,
        },
        work: SandboxWorkState::settled(NOW.into()),
        limits: SandboxLimits {
            max_workspaces: 4,
            max_agents_per_workspace: 4,
        },
        lifecycle: Default::default(),
        last_activity_at: NOW.into(),
        created_at: NOW.into(),
        updated_at: NOW.into(),
        retired_at: None,
        purge_after: None,
        revision: 7,
    };
    sandbox.lifecycle.home = Some(Box::new(home));
    sandbox.lifecycle.runtime_generation_high_water = 1;
    sandbox.validate().unwrap();
    (sandbox, status)
}

#[test]
fn takeover_runtime_ready_rule() {
    use cma_sandbox_ops::review_rules::takeover_runtime_ready;

    assert!(takeover_runtime_ready(false, None));
    assert!(takeover_runtime_ready(true, Some(Ok(()))));
    assert!(!takeover_runtime_ready(true, Some(Err(()))));
    assert!(!takeover_runtime_ready(true, None));
}

#[tokio::test]
async fn direct_open_requires_successful_takeover_hydration() {
    use cma_sandbox_ops::runtime_attachment::direct_open_runtime;
    use layer2_core::sandbox::store::{InMemorySandboxStore, SandboxStore};
    use layer3_adapter::{
        AdapterCapabilities, AdapterError, AgentOpenRequest, ConversationChannel,
        ConversationUpdate, ResourceReading, RetainedRuntimeAuthority, RuntimeAdoptionRequest,
        RuntimeHandle, SandboxAdapter, SandboxSpec,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct HydrationPort {
        calls: AtomicUsize,
        available: bool,
        revalidate: bool,
    }

    #[async_trait::async_trait]
    impl SandboxAdapter for HydrationPort {
        fn capabilities(&self) -> AdapterCapabilities {
            AdapterCapabilities::default()
        }

        async fn hydrate_retained_runtime(
            &self,
            request: &RuntimeAdoptionRequest,
            boot: Option<&str>,
            authority: &dyn RetainedRuntimeAuthority,
        ) -> layer3_adapter::Result<()> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            assert_eq!(request.handle.as_str(), "agent-sandbox:fixture");
            assert_eq!(request.generation, 1);
            assert_eq!(boot, None);
            if self.revalidate {
                authority.revalidate().await
            } else if self.available {
                Ok(())
            } else {
                Err(AdapterError::Unavailable(
                    "fixture hydration failure".into(),
                ))
            }
        }

        async fn provision(&self, _: &SandboxSpec) -> layer3_adapter::Result<RuntimeHandle> {
            panic!("direct Open cannot provision")
        }

        async fn reconnect_agent(
            &self,
            _: &RuntimeHandle,
            _: u64,
            _: &AgentOpenRequest,
            retained_settings: layer3_adapter::RetainedAgentSettings,
            _: &str,
            _: tokio::sync::mpsc::Sender<ConversationUpdate>,
        ) -> layer3_adapter::Result<ConversationChannel> {
            panic!("direct Open cannot reconnect: {retained_settings:?}")
        }

        async fn resources(&self, _: &RuntimeHandle) -> layer3_adapter::Result<ResourceReading> {
            panic!("direct Open cannot read usage")
        }

        async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
            panic!("direct Open cannot tear down a runtime")
        }
    }

    let (mut sandbox, process) = runtime_authority_fixture();
    sandbox.runtime.as_mut().unwrap().runtime_id = "agent-sandbox:fixture".into();
    let store = InMemorySandboxStore::default();
    let identity = (
        process.generation,
        process.boot_id.as_str(),
        process.home_identity.as_str(),
    );
    for (takeover, available, ready, calls) in [
        (false, false, true, 0),
        (true, false, false, 1),
        (true, true, true, 1),
    ] {
        let adapter = HydrationPort {
            calls: AtomicUsize::new(0),
            available,
            revalidate: false,
        };
        let runtime =
            direct_open_runtime(&adapter, "test", &store, &sandbox, identity, takeover).await;
        assert_eq!(
            runtime,
            ready.then(|| RuntimeHandle::new("agent-sandbox:fixture")),
        );
        assert_eq!(adapter.calls.load(Ordering::Relaxed), calls);
    }
    let mut same = sandbox.clone();
    same.revision = 1;
    let mut changed = same.clone();
    changed
        .lifecycle
        .home
        .as_mut()
        .unwrap()
        .receipt
        .as_mut()
        .unwrap()
        .storage_generation = "replacement-volume".into();
    let changed_store = InMemorySandboxStore::default();
    changed_store.create_sandbox(changed).await.unwrap();
    let same_store = InMemorySandboxStore::default();
    same_store.create_sandbox(same).await.unwrap();
    for (stored, accepted) in [(&same_store, true), (&changed_store, false)] {
        let adapter = HydrationPort {
            calls: AtomicUsize::new(0),
            available: true,
            revalidate: true,
        };
        let result = direct_open_runtime(&adapter, "test", stored, &sandbox, identity, true).await;
        assert_eq!(
            result,
            accepted.then(|| RuntimeHandle::new("agent-sandbox:fixture"))
        );
        assert_eq!(adapter.calls.load(Ordering::Relaxed), 1);
    }
}

#[test]
fn inspection_generation_rule() {
    assert!(matches!(
        inspection_generation(Some(0), b"agent-sandbox:fixture"),
        InspectionGeneration::Recorded(0)
    ));
    assert!(matches!(
        inspection_generation(None, b"agent-sandbox:fixture"),
        InspectionGeneration::Discover { no_list: true }
    ));
    assert!(matches!(
        inspection_generation(None, b"agent-sandboxing:fixture"),
        InspectionGeneration::Discover { no_list: false }
    ));
}

#[test]
fn first_observed_handle_rule() {
    assert_eq!(
        first_observed_handle(&["other", "runtime", "runtime"], "runtime"),
        Some(1),
    );
    assert_eq!(first_observed_handle(&["runtime-alt"], "runtime"), None);
    assert_eq!(first_observed_handle(&[], "runtime"), None);
}

#[test]
fn title_response_text_rule() {
    use cma_sandbox_ops::review_rules::{
        title_response_text, TitleOutputPiece, TitleTextSelection,
    };
    let rows = [
        TitleOutputPiece {
            parent: Some("reasoning"),
            kind: Some("output_text"),
            text: Some("skip"),
        },
        TitleOutputPiece {
            parent: Some("message"),
            kind: Some("output_text"),
            text: None,
        },
        TitleOutputPiece {
            parent: Some("message"),
            kind: Some("output_text"),
            text: Some("last"),
        },
    ];
    assert!(matches!(
        title_response_text(Some("direct"), &rows),
        TitleTextSelection::Direct("direct")
    ));
    assert!(matches!(
        title_response_text(Some(""), &rows),
        TitleTextSelection::Direct("")
    ));
    let TitleTextSelection::Piece(first) = title_response_text(None, &rows) else {
        panic!("the first message piece is selected without skipping empty text");
    };
    assert_eq!(first, 1);
    assert_eq!(rows[first].text, None);
    assert!(matches!(
        title_response_text(None, &rows[2..]),
        TitleTextSelection::Piece(0)
    ));
    assert!(matches!(
        title_response_text(None, &rows[..1]),
        TitleTextSelection::Missing
    ));
}

#[test]
fn public_bound_process_refusal_order() {
    use cma_sandbox_ops::runtime_attachment::validate_bound_inspection;
    use layer3_adapter::{
        AdapterError, RuntimeHandle, RuntimeInspection, RuntimeLifecycle, RuntimeObservation,
    };

    let (sandbox, process) = runtime_authority_fixture();
    let mut inspection = RuntimeInspection {
        observation: RuntimeObservation {
            sandbox_id: "sbx_authority".into(),
            generation: 1,
            handle: RuntimeHandle::new("runtime-old"),
            image_sha256: String::new(),
            spec_fingerprint: String::new(),
            runtime_contract: String::new(),
            lifecycle: RuntimeLifecycle {
                state: "Running".into(),
                reason: None,
            },
        },
        status: Some(process.clone()),
    };
    assert!(validate_bound_inspection(&sandbox, 1, &inspection).is_ok());
    inspection.status = None;
    inspection.observation.lifecycle.state = "Unknown".into();
    assert!(
        matches!(validate_bound_inspection(&sandbox, 1, &inspection), Err(AdapterError::Rejected(message)) if message == "provider did not adopt the exact bound runtime")
    );
    inspection.observation.lifecycle.state = "Running".into();
    assert!(
        matches!(validate_bound_inspection(&sandbox, 1, &inspection), Err(AdapterError::Rejected(message)) if message == "runtime process status missing")
    );
    let mut invalid = process.clone();
    invalid.generation = 2;
    inspection.status = Some(invalid);
    assert!(
        matches!(validate_bound_inspection(&sandbox, 1, &inspection), Err(AdapterError::Rejected(message)) if message == "runtime process identity is invalid")
    );
    let mut replacement = process;
    replacement.boot_id = "b".repeat(32);
    inspection.status = Some(replacement);
    assert!(
        matches!(validate_bound_inspection(&sandbox, 1, &inspection), Err(AdapterError::Unavailable(message)) if message == "bound runtime process was replaced; durable recovery is pending")
    );
    let mut legacy = sandbox.clone();
    legacy.lifecycle.home = None;
    legacy.runtime.as_mut().unwrap().boot_id = None;
    inspection.status = None;
    assert!(validate_bound_inspection(&legacy, 1, &inspection).is_ok());
}

#[test]
fn public_retained_journal_requires_the_exact_home() {
    use cma_sandbox_ops::runtime_mapping::sandbox_spec;
    use layer2_core::sandbox::RetainedRuntimePolicyBinding;
    use layer3_adapter::RuntimeStartupPolicyObservation;

    let (mut sandbox, process) = runtime_authority_fixture();
    assert_eq!(
        sandbox_spec(&sandbox, "test")
            .unwrap()
            .retained_journal_recovery,
        None
    );
    for enabled in [false, true] {
        sandbox.lifecycle.retained_startup_policy = Some(Box::new(RetainedRuntimePolicyBinding {
            observation: RuntimeStartupPolicyObservation {
                runtime: process.clone(),
                legacy_journal_recovery_enabled: enabled,
            },
        }));
        assert_eq!(
            sandbox_spec(&sandbox, "test")
                .unwrap()
                .retained_journal_recovery,
            Some(enabled)
        );
    }
    sandbox
        .lifecycle
        .retained_startup_policy
        .as_mut()
        .unwrap()
        .observation
        .runtime
        .home_identity = "foreign-home".into();
    assert_eq!(
        sandbox_spec(&sandbox, "test")
            .unwrap()
            .retained_journal_recovery,
        None
    );
}

#[path = "boundary/funding_contracts.rs"]
mod funding_contracts;

#[path = "../src/funding/tests/fixture.rs"]
mod funding_fixture;

#[path = "boundary/funding_ports.rs"]
mod funding_ports;

#[path = "boundary/operation_contracts.rs"]
mod operation_contracts;

#[path = "boundary/review_contracts.rs"]
mod review_contracts;

#[path = "boundary/funding_reconciliation.rs"]
mod funding_reconciliation;

#[path = "boundary/review_boundary.rs"]
mod review_boundary;

#[path = "boundary/worker_diagnostics.rs"]
mod worker_diagnostics;

#[path = "boundary/reconciliation_boundary.rs"]
mod reconciliation_boundary;

#[path = "boundary/worker_lifecycle.rs"]
mod worker_lifecycle;

#[path = "../src/worker/lifecycle/reopen_agent_fixture.rs"]
mod retained_agent_fixture;

#[path = "boundary/reopen.rs"]
mod reopen;

#[path = "boundary/prepared_workspace.rs"]
mod prepared_workspace;
#[path = "boundary/worker_custody.rs"]
mod worker_custody;

#[path = "boundary/capacity_recovery.rs"]
mod capacity_recovery;

#[path = "boundary/skill_publication.rs"]
mod skill_publication;

#[path = "boundary/ownership_pacing.rs"]
mod ownership_pacing;

#[path = "boundary/workspace_settlement.rs"]
mod workspace_settlement;

#[path = "boundary/workspace_config.rs"]
mod workspace_config;

#[path = "boundary/credential.rs"]
mod credential;
#[path = "boundary/inspection_park.rs"]
mod inspection_park;

#[path = "boundary/retry_worker.rs"]
mod retry_worker;

#[path = "boundary/home_worker.rs"]
mod home_worker;

#[path = "boundary/bootstrap.rs"]
mod bootstrap;

#[path = "boundary/reopen_publication.rs"]
mod reopen_publication;

#[path = "boundary/failure_worker.rs"]
mod failure_worker;

#[path = "boundary/authority_worker.rs"]
mod authority_worker;

#[path = "boundary/credential_material.rs"]
mod credential_material;

#[path = "boundary/credential_provenance.rs"]
mod credential_provenance;
#[path = "boundary/credential_provided.rs"]
mod credential_provided;

#[path = "boundary/funding_wire.rs"]
mod funding_wire;

#[path = "boundary/turn_timeout.rs"]
mod turn_timeout;

#[path = "boundary/skill.rs"]
mod skill;

#[path = "boundary/funding_review.rs"]
mod funding_review;

#[path = "boundary/retry_review.rs"]
mod retry_review;

#[path = "boundary/retained_connection.rs"]
mod retained_connection;

#[path = "boundary/agent_context.rs"]
mod agent_context;
#[path = "boundary/open_concurrency.rs"]
mod open_concurrency;
#[path = "boundary/startup_discovery.rs"]
mod startup_discovery;
#[path = "boundary/workspace_observations.rs"]
mod workspace_observations;

#[path = "boundary/workspace_receiver.rs"]
mod workspace_receiver;

#[path = "boundary/capacity_reconnect.rs"]
mod capacity_reconnect;

#[path = "boundary/retirement.rs"]
mod retirement;
#[path = "boundary/scoped_agent_control.rs"]
mod scoped_agent_control;
#[path = "boundary/prepared_connection.rs"]
mod prepared_connection;
#[path = "boundary/restart_attempt.rs"]
mod restart_attempt;
#[path = "boundary/control_custody.rs"]
mod control_custody;
#[path = "boundary/control_effects.rs"]
mod control_effects;

#[path = "boundary/home_retirement.rs"]
mod home_retirement;

#[path = "boundary/prepared_create.rs"]
mod prepared_create;

#[path = "boundary/unpublished_recovery.rs"]
mod unpublished_recovery;

#[path = "boundary/retained_control.rs"]
mod retained_control;

#[path = "boundary/capacity_scheduler.rs"]
mod capacity_scheduler;

#[path = "boundary/provenance_backfill.rs"]
mod provenance_backfill;

#[path = "boundary/outbox_worker.rs"]
mod outbox_worker;

#[path = "boundary/outbox_metrics.rs"]
mod outbox_metrics;

#[path = "boundary/pool_cleanup.rs"]
mod pool_cleanup;

#[path = "boundary/outbox_home.rs"]
mod outbox_home;

#[path = "boundary/outbox_credential.rs"]
mod outbox_credential;

#[path = "boundary/outbox_authority.rs"]
mod outbox_authority;

#[path = "boundary/outbox_channel.rs"]
mod outbox_channel;

#[path = "boundary/late_mint_patrol.rs"]
mod late_mint_patrol;

#[path = "boundary/outbox_debt.rs"]
mod outbox_debt;

#[path = "boundary/outbox_candidate.rs"]
mod outbox_candidate;

#[path = "boundary/outbox_reauthorization_admission.rs"]
mod outbox_reauthorization_admission;
#[path = "boundary/outbox_refill_recovery.rs"]
mod outbox_refill_recovery;

#[path = "boundary/outbox_settlement.rs"]
mod outbox_settlement;

#[path = "boundary/outbox_stored_identity.rs"]
mod outbox_stored_identity;

#[path = "boundary/outbox_finality.rs"]
mod outbox_finality;

#[path = "boundary/suggestion_envelope.rs"]
mod suggestion_envelope;

#[path = "boundary/runtime_mapping.rs"]
mod runtime_mapping;

#[path = "boundary/startup_hold_sweep.rs"]
mod startup_hold_sweep;

#[path = "boundary/reconciliation_telemetry_cases.rs"]
mod reconciliation_telemetry_cases;

#[path = "boundary/retained_custody.rs"]
mod retained_custody;

#[path = "boundary/direct_open.rs"]
mod direct_open;

#[path = "boundary/image_update_reopen.rs"]
mod image_update_reopen;

#[path = "boundary/image_stopped_source.rs"]
mod image_stopped_source;
#[path = "boundary/image_update_admission.rs"]
mod image_update_admission;

#[path = "boundary/lifecycle_admission.rs"]
mod lifecycle_admission;

#[path = "boundary/lifecycle_validation.rs"]
mod lifecycle_validation;

#[path = "boundary/lifecycle_authority.rs"]
mod lifecycle_authority;

#[path = "boundary/lifecycle_submission.rs"]
mod lifecycle_submission;

#[path = "boundary/lifecycle_custody.rs"]
mod lifecycle_custody;

#[path = "boundary/lifecycle_readiness.rs"]
mod lifecycle_readiness;

#[path = "boundary/lifecycle_guidance.rs"]
mod lifecycle_guidance;

#[path = "boundary/lifecycle_diagnostic.rs"]
mod lifecycle_diagnostic;

#[path = "boundary/lifecycle_setup.rs"]
mod lifecycle_setup;

#[path = "boundary/lifecycle_provision.rs"]
mod lifecycle_provision;

#[path = "boundary/lifecycle_tasks.rs"]
mod lifecycle_tasks;

#[path = "boundary/lifecycle_bootstrap.rs"]
mod lifecycle_bootstrap;

#[path = "boundary/title_prepared.rs"]
mod title_prepared;
#[path = "boundary/title_schedule.rs"]
mod title_schedule;

#[path = "boundary/startup_targets.rs"]
mod startup_targets;

#[path = "boundary/startup_batch.rs"]
mod startup_batch;

#[path = "boundary/direct_update_budget.rs"]
mod direct_update_budget;

#[path = "boundary/binding_hold_transition.rs"]
mod binding_hold_transition;

#[path = "boundary/lifecycle_arithmetic.rs"]
mod lifecycle_arithmetic;

#[path = "boundary/pending_homes.rs"]
mod pending_homes;

#[path = "boundary/reconciliation_platform.rs"]
mod reconciliation_platform;

#[path = "boundary/scheduler_diagnostics.rs"]
mod scheduler_diagnostics;

#[path = "boundary/retired_purge.rs"]
mod retired_purge;

#[path = "boundary/credential_delivery.rs"]
mod credential_delivery;

#[path = "boundary/scheduler_retry.rs"]
mod scheduler_retry;

#[path = "boundary/reconciliation_loss.rs"]
mod reconciliation_loss;

#[path = "boundary/agent_skill_authority.rs"]
mod agent_skill_authority;
#[path = "boundary/agent_skill_http.rs"]
mod agent_skill_http;
#[path = "boundary/reconciliation_orphan_runtime.rs"]
mod reconciliation_orphan_runtime;

#[path = "boundary/outbox_payable_mint.rs"]
mod outbox_payable_mint;

#[path = "boundary/outbox_pending_authorization.rs"]
mod outbox_pending_authorization;

#[path = "boundary/outbox_quota_release.rs"]
mod outbox_quota_release;

#[path = "boundary/outbox_stored_fields.rs"]
mod outbox_stored_fields;

#[path = "boundary/outbox_custody.rs"]
mod outbox_custody;

#[path = "boundary/outbox_prepared_home.rs"]
mod outbox_prepared_home;

#[path = "boundary/outbox_retire_plan.rs"]
mod outbox_retire_plan;

#[path = "boundary/outbox_row_state.rs"]
mod outbox_row_state;

#[path = "boundary/outbox_pool_claim_diagnostic.rs"]
mod outbox_pool_claim_diagnostic;
#[path = "boundary/outbox_pool_rollback.rs"]
mod outbox_pool_rollback;

#[path = "boundary/outbox_shared_values.rs"]
mod outbox_shared_values;

#[path = "boundary/sandbox_operation_renewal.rs"]
mod sandbox_operation_renewal;

#[path = "boundary/reconciliation_direct_attempt.rs"]
mod reconciliation_direct_attempt;

#[path = "boundary/ownership_acquisition.rs"]
mod ownership_acquisition;

#[path = "boundary/suggestion_worker.rs"]
mod suggestion_worker;

#[path = "boundary/reconciliation_maintenance.rs"]
mod reconciliation_maintenance;

#[path = "boundary/receiver_incarnation.rs"]
mod receiver_incarnation;

#[path = "boundary/unpublished_recovery_numbered.rs"]
mod unpublished_recovery_numbered;

#[path = "boundary/lifecycle_support.rs"]
mod lifecycle_support;

#[path = "boundary/receiver_placement.rs"]
mod receiver_placement;

#[path = "boundary/completion_lookup.rs"]
mod completion_lookup;

#[path = "boundary/startup_publication.rs"]
mod startup_publication;

#[path = "boundary/recovery_quiescence_error.rs"]
mod recovery_quiescence_error;

#[path = "boundary/home_transition.rs"]
mod home_transition;

#[path = "boundary/home_recovery.rs"]
mod home_recovery;

#[path = "boundary/native_image_anchor.rs"]
mod native_image_anchor;
#[path = "boundary/native_image_boot.rs"]
mod native_image_boot;
#[path = "boundary/native_image_reopen.rs"]
mod native_image_reopen;
#[path = "boundary/scoped_sandbox_dispatch.rs"]
mod scoped_sandbox_dispatch;

#[path = "boundary/receiver_provider_replay.rs"]
mod receiver_provider_replay;

#[path = "boundary/native_claim_cadence.rs"]
mod native_claim_cadence;

#[path = "boundary/outbox_debt_write.rs"]
mod outbox_debt_write;

#[path = "boundary/outbox_debt_settlement.rs"]
mod outbox_debt_settlement;

#[path = "boundary/revive_predecessor.rs"]
mod revive_predecessor;

#[path = "boundary/reopen_output.rs"]
mod reopen_output;
use cma_sandbox_ops::worker::lifecycle::reopen_output_rules;
#[path = "../src/worker/lifecycle/reopen_output.rs"]
mod reopen_output_driver;

#[path = "boundary/capacity_recovery_worker.rs"]
mod capacity_recovery_worker;

#[path = "boundary/agent_skill_response.rs"]
mod agent_skill_response;

#[path = "boundary/lifecycle_labels.rs"]
mod lifecycle_labels;

#[path = "boundary/agent_skill_transport.rs"]
mod agent_skill_transport;
