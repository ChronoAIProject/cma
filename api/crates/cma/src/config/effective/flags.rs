//! Public rollout settings resolved by the original configuration parsers.

use super::*;

macro_rules! declare_flags {
    ($($name:ident => $scope:ident, $execution:expr, $backend_free:expr;)*) => {
        cma_effective_config::settings! { DESCRIPTORS {
            $(pub(crate) $name: bool = Setting::boolean(stringify!($name), Scope::$scope, ReadPhase::Startup);)*
        }}

        pub(super) fn input(name: &str) -> Option<Input> {
            match name {
                $(stringify!($name) => Some(Input::Bool(&$name)),)*
                _ => None,
            }
        }

        pub(super) fn observe(config: &StartupConfig, reads: &Sources, recorder: &mut Recorder) {
            match config {
                StartupConfig::Execution(config) => {
                    $(resolve_flag(&$name, config.as_ref(), $execution, reads, recorder);)*
                }
                StartupConfig::BackendFree(config) => {
                    $(resolve_flag(&$name, config.as_ref(), $backend_free, reads, recorder);)*
                }
            }
        }
    };
}

fn resolve_flag<C>(
    setting: &'static Setting<bool>,
    config: &C,
    project: impl FnOnce(&C) -> Option<bool>,
    reads: &Sources,
    recorder: &mut Recorder,
) {
    match (reads.origin(setting), project(config)) {
        (Some(source), Some(value)) => recorder.resolve(setting, value, source),
        (_, None) => recorder.mark(setting, State::NotApplicable(Reason::ConditionDisabled)),
        (None, Some(_)) => {}
    }
}

declare_flags! {
    CHRONO_EFFECTIVE_CONFIG_READBACK_ENABLED => Serve, |c: &Config| Some(c.effective_config_readback), |c: &BackendFreeConfig| Some(c.effective_config_readback);
    CHRONO_ACCESS_SNAPSHOT_SESSION_ENABLED => Execution, |c: &Config| Some(c.features.access_snapshot_session), |_| None;
    CHRONO_ACCOUNT_DELETION_ENABLED => Execution, |c: &Config| Some(c.account_deletion_enabled), |_| None;
    CHRONO_ACCOUNT_PRIVACY_EXPORT_ENABLED => Execution, |c: &Config| Some(c.features.privacy_export_enabled), |_| None;
    CHRONO_AGENT_CONFIRMED_OPEN_CLOSE_ENABLED => Execution, |c: &Config| Some(c.features.confirmed_open_close_enabled), |_| None;
    CHRONO_AGENT_CONTROL_ADMISSION_ENABLED => Execution, |c: &Config| Some(c.control_admission.enabled), |_| None;
    CHRONO_ACTIVITY_ASYNC_ENABLED => Execution, |c: &Config| Some(c.activity_async_enabled), |_| None;
    CHRONO_ACTIVITY_INGRESS_AUDIT_ENABLED => Execution, |c: &Config| Some(c.activity_ingress_audit_enabled), |_| None;
    CHRONO_ACTIVITY_OPERATIONAL_READ_SAMPLING_ENABLED => Execution, |c: &Config| Some(c.activity_operational_read_sampling_enabled), |_| None;
    CHRONO_ADMIN_RUNTIME_INVENTORY_ENABLED => Execution, |c: &Config| Some(c.features.admin_runtime_inventory), |_| None;
    CHRONO_ADMISSION_CEILINGS_WRITES_ENABLED => Serve, |c: &Config| Some(c.features.admission_ceilings_writes_enabled), |c: &BackendFreeConfig| Some(c.admission_ceilings_writes);
    CHRONO_ADMISSION_CONTROL_WRITES_ENABLED => Execution, |c: &Config| Some(c.features.admission_control_writes_enabled), |_| None;
    CHRONO_AGENT_APPROVAL_BOUNDED_READS_ENABLED => Execution, |c: &Config| Some(c.features.bounded_approval_reads), |_| None;
    CHRONO_AGENT_CAPACITY_RECOVERY_ENABLED => Execution, |c: &Config| Some(c.features.capacity_recovery_enabled), |_| None;
    CHRONO_AGENT_CLEANUP_CONTINUATION_ENABLED => Execution, |c: &Config| Some(c.features.cleanup_continuation_enabled), |_| None;
    CHRONO_AGENT_CLOSE_RETRY_BOUNDED_ENABLED => Execution, |c: &Config| Some(c.features.bounded_close_retries), |_| None;
    CHRONO_AGENT_CONTROL_WRITE_COORDINATION_ENABLED => Execution, |c: &Config| Some(c.features.agent_control_write_coordination), |_| None;
    CHRONO_AGENT_DISCOVERY_IDLE_PACING_ENABLED => Execution, |c: &Config| Some(c.features.pace_idle_agent_discovery), |_| None;
    CHRONO_AGENT_ENVIRONMENT_ASYNC_ENABLED => Execution, |c: &Config| Some(c.features.agent_environment_async), |_| None;
    CHRONO_AGENT_EVENT_PAGE_SINGLE_FENCE_ENABLED => Execution, |c: &Config| Some(c.features.single_fence_event_pages), |_| None;
    CHRONO_AGENT_EVENT_STREAM_WAKE_ENABLED => Execution, |c: &Config| Some(c.features.agent_event_stream_wake), |_| None;
    CHRONO_AGENT_FILE_RENAME_ENABLED => Execution, |c: &Config| Some(c.features.agent_file_rename), |_| None;
    CHRONO_AGENT_FILE_PREVIEW_PEER_IDENTITY_ENABLED => Execution, |c: &Config| Some(c.features.agent_file_preview_peer_identity), |_| None;
    CHRONO_AGENT_FILE_READ_TIMINGS_ENABLED => Execution, |c: &Config| Some(c.features.agent_file_read_timings), |_| None;
    CHRONO_AGENT_FILE_SINGLE_EXCHANGE_ENABLED => Execution, |c: &Config| Some(c.features.agent_file_single_exchange), |_| None;
    CHRONO_AGENT_FILE_WRITE_HANDOFF_ENABLED => Execution, |c: &Config| Some(c.features.agent_file_write_handoff), |_| None;
    CHRONO_AGENT_INCREMENTAL_TEXT_ENABLED => Execution, |c: &Config| Some(c.features.incremental_text), |_| None;
    CHRONO_AGENT_LEGACY_ANSWER_PROOFS_ENABLED => Execution, |c: &Config| Some(c.features.legacy_answer_proofs), |_| None;
    CHRONO_AGENT_INSPECTION_PARKING_ENABLED => Execution, |c: &Config| Some(c.features.agent_inspection_parking), |_| None;
    CHRONO_AGENT_LIVE_BUFFER_BUDGET_ENABLED => Execution, |c: &Config| Some(c.features.bounded_live_fragments), |_| None;
    CHRONO_AGENT_LOG_ACTIVE_PROOFS_ENABLED => Execution, |c: &Config| Some(c.features.active_log_proofs), |_| None;
    CHRONO_AGENT_LOG_SCAN_COOPERATIVE_ENABLED => Execution, |c: &Config| Some(c.features.agent_log_scan_cooperative_enabled), |_| None;
    CHRONO_AGENT_LOG_SEGMENT_ADOPTION_ENABLED => Execution, |c: &Config| Some(c.features.segment_adoption_enabled), |_| None;
    CHRONO_AGENT_MANAGER_FAILURE_CONTAINMENT_ENABLED => Execution, |c: &Config| Some(c.features.am_failure_containment_enabled), |_| None;
    CHRONO_AGENT_MANAGER_REPLICAS_ENABLED => Execution, |c: &Config| Some(c.agent_manager_replicas.is_some()), |_| None;
    CHRONO_AGENT_MODEL_CREDIT_REQUIRED => Execution, |c: &Config| Some(c.features.model_credit_required), |_| None;
    CHRONO_AGENT_MODEL_DISCOVERY_CACHE_ENABLED => Execution, |c: &Config| Some(c.features.agent_model_discovery_cache), |_| None;
    CHRONO_AGENT_OUTPUT_QUIET_COALESCE_ENABLED => Execution, |c: &Config| Some(c.features.quiet_output.is_some()), |_| None;
    CHRONO_AGENT_OWNERSHIP_RETRY_HINT_ENABLED => Execution, |c: &Config| Some(c.features.ownership_retry_hints_enabled), |_| None;
    CHRONO_AGENT_OWNER_STOP_SETTLEMENT_ENABLED => Execution, |c: &Config| Some(c.features.owner_stop_settlement_enabled), |_| None;
    CHRONO_AGENT_PARENT_NOT_READY_PACING_ENABLED => Execution, |c: &Config| Some(c.features.parent_not_ready_pacing_enabled), |_| None;
    CHRONO_AGENT_RECONCILIATION_DEFER_FOREIGN_OWNERSHIP_ENABLED => Execution, |c: &Config| c.agent_manager_replicas.as_ref().map(|r| r.defer_foreign_reconciliation), |_| None;
    CHRONO_AGENT_RECONCILIATION_EVENT_DRIVEN_ENABLED => Execution, |c: &Config| Some(c.features.event_driven_reconciliation), |_| None;
    CHRONO_AGENT_RECONCILIATION_IDLE_PACING_ENABLED => Execution, |c: &Config| Some(c.features.pace_idle_agent_reconciliation), |_| None;
    CHRONO_AGENT_RECONCILIATION_RESUME_ENABLED => Execution, |c: &Config| Some(c.features.resume_agent_reconciliation), |_| None;
    CHRONO_AGENT_RECONCILIATION_SKIP_INELIGIBLE_OWNERSHIP_ENABLED => Execution, |c: &Config| c.agent_manager_replicas.as_ref().map(|r| r.skip_ineligible_reconciliation), |_| None;
    CHRONO_AGENT_RECONCILIATION_VALIDATION_REUSE_ENABLED => Execution, |c: &Config| Some(c.features.agent_connection_observations), |_| None;
    CHRONO_AGENT_RESPONSE_BOUNDED_READS_ENABLED => Execution, |c: &Config| Some(c.features.bounded_response_reads), |_| None;
    CHRONO_AGENT_RETRY_SINGLE_MARKER_ENABLED => Execution, |c: &Config| Some(c.features.retry_single_marker_enabled), |_| None;
    CHRONO_AGENT_SANDBOX_ENABLED => Execution, |c: &Config| Some(c.runtime.agent_sandbox.is_some()), |_| None;
    CHRONO_AGENT_SESSION_GUIDANCE_V4_ENABLED => Execution, |c: &Config| Some(c.features.session_guidance_v4), |_| None;
    CHRONO_AGENT_SESSION_GUIDANCE_V5_ENABLED => Execution, |c: &Config| Some(c.features.session_guidance_v5), |_| None;
    CHRONO_AGENT_SESSION_GUIDANCE_V6_ENABLED => Execution, |c: &Config| Some(c.features.session_guidance_v6), |_| None;
    CHRONO_AGENT_SESSION_GUIDANCE_V7_ENABLED => Execution, |c: &Config| Some(c.features.session_guidance_v7), |_| None;
    CHRONO_AGENT_SESSION_GUIDANCE_V8_ENABLED => Execution, |c: &Config| Some(c.features.session_guidance_v8), |_| None;
    CHRONO_AGENT_SETTINGS_OWNER_RELAY_ENABLED => Execution, |c: &Config| Some(c.features.agent_settings_owner_relay), |_| None;
    CHRONO_AGENT_SHARED_OBSERVATION_ENABLED => Execution, |c: &Config| Some(c.features.agent_shared_observation), |_| None;
    CHRONO_AGENT_SKILL_UPGRADE_ENABLED => Execution, |c: &Config| Some(c.features.agent_skill_upgrade_enabled), |_| None;
    CHRONO_AGENT_STARTUP_SIBLING_HOLD_ENABLED => Execution, |c: &Config| Some(c.features.startup_sibling_hold_enabled), |_| None;
    CHRONO_AGENT_TITLE_BOUNDED_READS_ENABLED => Execution, |c: &Config| Some(c.features.bounded_title_reads), |_| None;
    CHRONO_AGENT_TRANSCRIPT_BOUNDED_READS_ENABLED => Execution, |c: &Config| Some(c.features.bounded_transcript_reads), |_| None;
    CHRONO_AGENT_USAGE_BOUNDED_READS_ENABLED => Execution, |c: &Config| Some(c.features.bounded_usage_reads), |_| None;
    CHRONO_AGUI_BOUNDED_REPLAY_ENABLED => Execution, |c: &Config| Some(c.features.agui_bounded_replay), |_| None;
    CHRONO_AM_BATCH_OWNERSHIP_RENEWAL => Execution, |c: &Config| Some(c.features.batch_ownership_renewal), |_| None;
    CHRONO_AM_EMPTY_WARM_POOL_STARTUP_ENABLED => Execution, |c: &Config| Some(c.features.am_empty_warm_pool_startup), |_| None;
    CHRONO_AM_MEMBER_WRITE_ADMISSION_ENABLED => Execution, |c: &Config| Some(c.features.am_member_write_admission), |_| None;
    CHRONO_AM_STARTUP_HEALTH_SERVING_ENABLED => Execution, |c: &Config| Some(c.features.am_startup_health_serving), |_| None;
    CHRONO_AUTH_BROWSER_SESSION_JOIN_ENABLED => Serve, |c: &Config| Some(c.browser_session_join_enabled), |c: &BackendFreeConfig| Some(c.browser_session_join);
    CHRONO_BINDING_CONVERSATION_RESET_ENABLED => Execution, |c: &Config| Some(c.gateway.as_ref().is_some_and(|g| g.conversation_reset_enabled)), |_| None;
    CHRONO_BINDING_DIAGNOSTICS_ENABLED => Execution, |c: &Config| Some(c.features.binding_diagnostics), |_| None;
    CHRONO_BOT_EFFECT_RESERVATIONS_ENABLED => Execution, |c: &Config| Some(c.features.bot_effect_reservations), |_| None;
    CHRONO_BOUNDED_INACTIVITY_LEGACY_LOG_ENABLED => Execution, |c: &Config| Some(c.features.bounded_inactivity_legacy_log), |_| None;
    CHRONO_CMAEG_BINDING_PREPARATION_ENABLED => Execution, |c: &Config| Some(c.gateway.as_ref().is_some_and(|g| g.binding_preparation_enabled)), |_| None;
    CHRONO_CMAEG_CONTEXT_DIAGNOSTICS_ENABLED => Execution, |c: &Config| Some(c.features.context_diagnostics), |_| None;
    CHRONO_CMAEG_RETAINED_CONTEXT_LOOKUP_ENABLED => Execution, |c: &Config| Some(c.features.retained_context_lookup), |_| None;
    CHRONO_COMMAND_CANCEL_WAKE_ENABLED => Execution, |c: &Config| Some(c.features.command_cancel_wake), |_| None;
    CHRONO_COMMAND_RECONCILE_PACING_ENABLED => Execution, |c: &Config| Some(c.features.command_reconcile_pacing), |_| None;
    CHRONO_COMPUTER_RECOVERY_ENABLED => Execution, |c: &Config| Some(c.features.computer_recovery_enabled), |_| None;
    CHRONO_CREDENTIAL_RETIREMENT_RECEIPTS => Execution, |c: &Config| Some(c.features.credential_retirement_receipts), |_| None;
    CHRONO_CREATE_REFUSAL_EVIDENCE_ENABLED => Execution, |c: &Config| Some(c.features.create_refusal_evidence), |_| None;
    CHRONO_DOCUMENT_DELETION_ENABLED => Execution, |c: &Config| Some(c.features.document_deletion), |_| None;
    CHRONO_DOCUMENT_OBJECT_DELETION_ENABLED => Execution, |c: &Config| Some(c.features.document_object_deletion), |_| None;
    CHRONO_DOCUMENT_QUOTAS_ENABLED => Execution, |c: &Config| Some(c.features.document_quotas), |_| None;
    CHRONO_DOCUMENT_RECLAIM_ENABLED => Execution, |c: &Config| Some(c.features.document_reclamation), |_| None;
    CHRONO_DOCUMENT_REVOCATION_RESERVE_ENABLED => Execution, |c: &Config| Some(c.features.document_revocation_reserve), |_| None;
    CHRONO_DOCUMENT_SOURCE_COMMITS_ENABLED => Execution, |c: &Config| Some(c.features.document_source_commits), |_| None;
    CHRONO_EMPTY_DISCOVERY_COALESCING_ENABLED => Execution, |c: &Config| Some(c.features.empty_discovery), |_| None;
    CHRONO_ERASURE_RETAIN_LEGAL_CONSENTS => Execution, |c: &Config| Some(c.retain_legal_consents), |_| None;
    CHRONO_ERASURE_SANDBOX_CLAIMS => Execution, |c: &Config| Some(c.account_erasure_sandbox_claims), |_| None;
    CHRONO_FIXED_PIN_COLD_POOL_DISCOVERY_ENABLED => Execution, |c: &Config| Some(c.features.fixed_pin_cold_pool_discovery), |_| None;
    CHRONO_FRESH_MACHINE_IMAGE_ORIGIN_ENABLED => Execution, |c: &Config| Some(c.features.fresh_machine_image_origin_enabled), |_| None;
    CHRONO_GITHUB_CONNECTION_APPROVAL_ENABLED => Execution, |c: &Config| Some(c.features.github_connection_approval), |_| None;
    CHRONO_GITHUB_CONNECTION_RECOVERY_ENABLED => Execution, |c: &Config| Some(c.features.github_connection_recovery), |_| None;
    CHRONO_GITHUB_REPOSITORY_PREFLIGHT_ENABLED => Execution, |c: &Config| Some(c.features.github_repository_preflight), |_| None;
    CHRONO_HOME_BACKUP_ENABLED => Execution, |c: &Config| Some(c.features.home_backup_enabled), |_| None;
    CHRONO_HOME_BACKUP_EXPIRY_ENABLED => Execution, |c: &Config| Some(c.features.home_backup_expiry_enabled), |_| None;
    CHRONO_INGRESS_COORDINATOR_ENABLED => Execution, |c: &Config| Some(c.features.coordinated_ingress), |_| None;
    CHRONO_LIFECYCLE_FAILURE_METADATA_ENABLED => Execution, |c: &Config| Some(c.lifecycle_failure_metadata_enabled), |_| None;
    CHRONO_MODEL_BUDGET_WRITES_ENABLED => Serve, |c: &Config| Some(c.features.model_budget_writes_enabled), |c: &BackendFreeConfig| Some(c.model_budget_writes);
    CHRONO_MODEL_REQUEST_BUDGET_WRITES_ENABLED => Serve, |c: &Config| Some(c.features.model_request_budget_writes_enabled), |c: &BackendFreeConfig| Some(c.model_request_budget_writes);
    CHRONO_NATIVE_CLOSE_AGENT_LANE_ENABLED => Execution, |c: &Config| Some(c.features.native_close_agent_lane), |_| None;
    CHRONO_NATIVE_POOL_DISPATCH_MARKER_ENABLED => Execution, |c: &Config| Some(c.runtime.native_pool_dispatch_marker), |_| None;
    CHRONO_NATIVE_PREPARED_GUIDANCE_ALIGNMENT_ENABLED => Execution, |c: &Config| Some(c.features.native_prepared_guidance_alignment_enabled), |_| None;
    CHRONO_NATIVE_RETIREMENT_CAPTURE_ENABLED => Execution, |c: &Config| Some(c.features.native_retirement_capture_enabled), |_| None;
    CHRONO_NATIVE_RETIREMENT_FINALITY_ENABLED => Execution, |c: &Config| Some(c.features.native_retirement_finality_enabled), |_| None;
    CHRONO_NYXID_PROXY_ENABLED => Serve, |c: &Config| Some(c.features.nyxid_proxy), |c: &BackendFreeConfig| Some(c.nyxid_proxy);
    CHRONO_NYXID_PROXY_REPLAY_PRINCIPAL_ENABLED => Execution, |c: &Config| Some(c.features.nyxid_proxy_replay_principal), |_| None;
    CHRONO_NYXID_PROXY_REQUIRE_REQUEST_PROOF => Serve, |c: &Config| Some(c.features.nyxid_proxy_require_request_proof), |c: &BackendFreeConfig| Some(c.nyxid_proxy_require_request_proof);
    CHRONO_NYXID_RESOURCE_REQUEST_ENABLED => Serve, |c: &Config| Some(c.features.nyxid_resource_request), |c: &BackendFreeConfig| Some(c.nyxid_resource_request);
    CHRONO_NYXID_SANDBOX_BILLING_ENABLED => Execution, |c: &Config| Some(c.sandbox_billing.is_some()), |_| None;
    CHRONO_OBSERVATION_OPEN_TRACE_ENABLED => Execution, |c: &Config| Some(c.observation_open_trace), |_| None;
    CHRONO_OWNERSHIP_CLEANUP_PACING_ENABLED => Execution, |c: &Config| Some(c.features.ownership_cleanup_pacing), |_| None;
    CHRONO_OWNER_AGENT_RESTART_ENABLED => Execution, |c: &Config| Some(c.features.owner_agent_restart_enabled), |_| None;
    CHRONO_PENDING_HOME_RECONCILIATION_ENABLED => Execution, |c: &Config| Some(c.features.pending_home_reconciliation), |_| None;
    CHRONO_PLATFORM_COUNTER_SHARDS_ENABLED => Serve, |c: &Config| Some(c.features.platform_counter_shards), |c: &BackendFreeConfig| Some(c.platform_counter_shards);
    CHRONO_PLATFORM_SPEND_WRITES_ENABLED => Serve, |c: &Config| Some(c.features.platform_spend_writes_enabled), |c: &BackendFreeConfig| Some(c.platform_spend_writes);
    CHRONO_PUBLIC_OWNER_SANDBOX_LIMIT_ENABLED => Execution, |c: &Config| Some(c.public_owner_sandbox_limit.is_some()), |_| None;
    CHRONO_PUBLIC_REPOSITORY_SNAPSHOT_ENABLED => Execution, |c: &Config| Some(c.public_repository_snapshot_enabled), |_| None;
    CHRONO_READ_FRAME_BUDGET_ENABLED => Execution, |c: &Config| Some(c.features.retain_read_frames), |_| None;
    CHRONO_RECEIVER_HOUSEKEEPING_CONTAINMENT_ENABLED => Execution, |c: &Config| Some(c.features.receiver_housekeeping_containment), |_| None;
    CHRONO_RESOURCE_LIST_BATCH_READS_ENABLED => Execution, |c: &Config| Some(c.features.resource_list_batch_reads), |_| None;
    CHRONO_RESPONSE_CONTROL_RECEIPT_LOOKUP_ENABLED => Execution, |c: &Config| Some(c.features.control_receipt_lookup), |_| None;
    CHRONO_RESPONSE_INPUT_RECEIPT_READ_ONLY_ENABLED => Execution, |c: &Config| Some(c.features.read_only_input_receipts), |_| None;
    CHRONO_RESPONSE_PAGED_EVENTS_ENABLED => Execution, |c: &Config| Some(c.features.paged_response_events), |_| None;
    CHRONO_RETAINED_REOPEN_ENABLED => Execution, |c: &Config| Some(c.features.retained_reopen_enabled), |_| None;
    CHRONO_RETAINED_REPEAT_REOPEN_ENABLED => Execution, |c: &Config| Some(c.features.retained_repeat_reopen_enabled), |_| None;
    CHRONO_RETAINED_RUNTIME_TRANSITIONS_ENABLED => Execution, |c: &Config| Some(c.runtime.retained_runtime_writes.enabled()), |_| None;
    CHRONO_RETAINED_SUSPENDED_REOPEN_ENABLED => Execution, |c: &Config| Some(c.features.retained_suspended_reopen_enabled), |_| None;
    CHRONO_RETAIN_OPENSANDBOX => Execution, |c: &Config| Some(c.runtime.retain_opensandbox), |_| None;
    CHRONO_RETIREMENT_REAUTHORIZATION_ENABLED => Execution, |c: &Config| Some(c.features.retirement_reauthorization), |_| None;
    CHRONO_REVIEWED_SANDBOX_RETIREMENT_ENABLED => Execution, |c: &Config| Some(c.features.reviewed_sandbox_retirement_enabled), |_| None;
    CHRONO_RUNTIME_CANARY_WRITE_ENABLED => Execution, |c: &Config| Some(c.runtime.runtime_canary_writes.enabled()), |_| None;
    CHRONO_RUNTIME_IMAGE_ORIGIN_ENABLED => Execution, |c: &Config| Some(c.features.runtime_image_origin_enabled), |_| None;
    CHRONO_RUNTIME_JSON_RETENTION_BOUNDS_ENABLED => Execution, |c: &Config| Some(c.features.retained_json), |_| None;
    CHRONO_RUNTIME_LOSS_BOUNDED_PROOF_ENABLED => Execution, |c: &Config| Some(c.features.runtime_loss_bounded_proof_enabled), |_| None;
    CHRONO_RUNTIME_OUTPUT_JSON_BUDGET_ENABLED => Execution, |c: &Config| Some(c.features.output_json_budget), |_| None;
    CHRONO_RUNTIME_MIGRATION_ENABLED => Execution, |c: &Config| Some(c.runtime.migration.enabled), |_| None;
    CHRONO_RUNTIME_PERMISSION_BOUNDS_ENABLED => Execution, |c: &Config| Some(c.features.bounded_permission_state), |_| None;
    CHRONO_RUNTIME_POINTER_ENABLED => Execution, |c: &Config| Some(c.runtime.runtime_pointer.as_ref().is_some_and(|p| p.can_follow())), |_| None;
    CHRONO_RUNTIME_RAW_OUTPUT_BOUNDS_ENABLED => Execution, |c: &Config| Some(c.features.bounded_raw_output), |_| None;
    CHRONO_RUNTIME_SWITCH_WRITES_ENABLED => Serve, |c: &Config| Some(c.runtime_switch_writes), |c: &BackendFreeConfig| Some(c.runtime_switch_writes);
    CHRONO_RUNTIME_SHARED_OUTPUT_ENABLED => Execution, |c: &Config| Some(c.features.shared_runtime_output), |_| None;
    CHRONO_RUNTIME_UPDATE_RELAY_BOUNDED_ENABLED => Execution, |c: &Config| Some(c.features.bounded_update_relay), |_| None;
    CHRONO_RUNTIME_UPDATE_REOPEN_OUTPUT_REFUSAL_ENABLED => Execution, |c: &Config| Some(c.features.reopen_output_refusal_enabled), |_| None;
    CHRONO_SANDBOX_AGENT_PROJECTION_ENABLED => Execution, |c: &Config| Some(c.features.sandbox_agent_projection), |_| None;
    CHRONO_SANDBOX_BATCHED_READS_ENABLED => Execution, |c: &Config| Some(c.features.sandbox_batched_reads), |_| None;
    CHRONO_SANDBOX_BINDING_HOLD_METRICS_ENABLED => Execution, |c: &Config| Some(c.features.sandbox_binding_hold_metrics), |_| None;
    CHRONO_SANDBOX_CREATION_OUTCOME_LEGACY_CUSTODY => Execution, |c: &Config| c.creation_outcomes.as_ref().map(|value| value.legacy_custody), |_| None;
    CHRONO_DOCUMENT_STORAGE_RESILIENCE_ENABLED => Execution, |c: &Config| c.document_storage.as_ref().map(|value| value.resilience_enabled), |_| None;
    CHRONO_SANDBOX_CREATION_OUTCOME_LOOKUP_ENABLED => Execution, |c: &Config| Some(c.creation_outcomes.is_some()), |_| None;
    CHRONO_SANDBOX_CREATION_TERMINAL_SETTLEMENT_ENABLED => Execution, |c: &Config| c.creation_outcomes.as_ref().map(|o| o.terminal_settlement), |_| None;
    CHRONO_SANDBOX_CREATION_VALIDATION_SETTLEMENT_ENABLED => Execution, |c: &Config| c.creation_outcomes.as_ref().map(|o| o.validation_settlement), |_| None;
    CHRONO_SANDBOX_DETAIL_ENRICHMENT_CONCURRENT_ENABLED => Execution, |c: &Config| Some(c.features.concurrent_sandbox_detail_enrichment), |_| None;
    CHRONO_SANDBOX_DETAIL_TIMINGS_ENABLED => Execution, |c: &Config| Some(c.features.sandbox_detail_timings), |_| None;
    CHRONO_SANDBOX_NATIVE_CLAIM_GUARD_ENABLED => Execution, |c: &Config| c.runtime.agent_sandbox.as_ref().map(|a| a.native_claim_guard_enabled), |_| None;
    CHRONO_SANDBOX_NATIVE_CREATE_RETRY_ENABLED => Execution, |c: &Config| Some(c.features.native_create_retry_enabled), |_| None;
    CHRONO_SANDBOX_NATIVE_HOME_READINESS_RECHECK_ENABLED => Execution, |c: &Config| Some(c.features.native_home_readiness_recheck_enabled), |_| None;
    CHRONO_SANDBOX_NATIVE_INSTALL_FALLBACK_ENABLED => Execution, |c: &Config| Some(c.features.native_install_fallback_enabled), |_| None;
    CHRONO_SANDBOX_NATIVE_PUBLISHER_REOPEN_FALLBACK_ENABLED => Execution, |c: &Config| Some(c.features.native_publisher_reopen_fallback_enabled), |_| None;
    CHRONO_SANDBOX_NATIVE_RESUME_PLACEMENT_ENABLED => Execution, |c: &Config| c.runtime.agent_sandbox.as_ref().map(|a| a.native_resume_placement_enabled), |_| None;
    CHRONO_SANDBOX_PROFILE_READABILITY_ENABLED => Execution, |c: &Config| Some(c.features.sandbox_profile_readability), |_| None;
    CHRONO_SANDBOX_RECONCILIATION_RESERVED_LANE_ENABLED => Execution, |c: &Config| Some(c.features.sandbox_reconciliation_reserved_lane), |_| None;
    CHRONO_SANDBOX_RUNTIME_STARTUP_BREAKER_ENABLED => Execution, |c: &Config| c.runtime.agent_sandbox.as_ref().map(|a| a.runtime_startup_breaker_enabled), |_| None;
    CHRONO_SANDBOX_SNAPSHOT_READS_ENABLED => Execution, |c: &Config| Some(c.features.sandbox_snapshot_reads), |_| None;
    CHRONO_SANDBOX_USAGE_CAPTURE_ENABLED => Execution, |c: &Config| Some(c.usage_capture.is_some()), |_| None;
    CHRONO_SANDBOX_USAGE_COMPLETENESS_ENABLED => Execution, |c: &Config| c.usage_capture.as_ref().map(|u| u.completeness_enabled), |_| None;
    CHRONO_SANDBOX_USAGE_EXPORT_ENABLED => Execution, |c: &Config| Some(c.usage_export.is_some()), |_| None;
    CHRONO_SANDBOX_USAGE_MEASURED_ENABLED => Execution, |c: &Config| Some(c.usage_measured), |_| None;
    CHRONO_SERVER_RATE_ANONYMOUS_PUBLIC_ENABLED => Serve, |c: &Config| Some(c.rate_limits.anonymous_public.enabled), |c: &BackendFreeConfig| Some(c.rate_limits.anonymous_public.enabled);
    CHRONO_SERVER_RATE_CONTROL_ENABLED => Serve, |c: &Config| Some(c.rate_limits.control_tier_enabled), |c: &BackendFreeConfig| Some(c.rate_limits.control_tier_enabled);
    CHRONO_SERVER_RATE_DEFAULT_LEASE_ENABLED => Serve, |c: &Config| Some(c.rate_limits.default_lease_enabled), |c: &BackendFreeConfig| Some(c.rate_limits.default_lease_enabled);
    CHRONO_SERVER_RATE_RESPONSE_INPUT_ENABLED => Serve, |c: &Config| Some(c.rate_limits.response_input_tier_enabled), |c: &BackendFreeConfig| Some(c.rate_limits.response_input_tier_enabled);
    CHRONO_SERVICE_AUTHORIZATION_ENABLED => Execution, |c: &Config| Some(c.features.service_authorization), |_| None;
    CHRONO_SILENT_SIGN_IN_ENABLED => Serve, |c: &Config| Some(c.features.silent_sign_in), |c: &BackendFreeConfig| Some(c.silent_sign_in);
    CHRONO_STALE_TURN_RECONCILIATION_ENABLED => Execution, |c: &Config| Some(c.features.stale_turn_reconciliation), |_| None;
    CHRONO_STALE_TURN_TERMINAL_ENABLED => Execution, |c: &Config| Some(c.features.stale_turn_terminal), |_| None;
    CHRONO_STARTUP_DOCUMENT_CONTAINMENT_ENABLED => Execution, |c: &Config| Some(c.features.startup_document_containment), |_| None;
    CHRONO_STARTUP_NATIVE_HOME_HOLD_ENABLED => Execution, |c: &Config| Some(c.features.startup_native_home_hold_enabled), |_| None;
    CHRONO_STRICT_INACTIVITY_SESSION_EVIDENCE_ENABLED => Execution, |c: &Config| Some(c.features.strict_inactivity_session_evidence), |_| None;
    CHRONO_TERMINAL_OBSERVATION_ENABLED => Execution, |c: &Config| Some(c.terminal_observation), |_| None;
    CHRONO_TRIGGER_COMMAND_ADMISSION_ENABLED => Execution, |c: &Config| Some(c.features.trigger_command_admission), |_| None;
    CHRONO_USAGE_ALLOCATION_ROLLUPS_ENABLED => Execution, |c: &Config| Some(c.usage_metrics.views.allocation_rollups_enabled), |_| None;
    CHRONO_USAGE_BILLING_ENABLED => Execution, |c: &Config| Some(c.usage_billing.is_some()), |_| None;
    CHRONO_USAGE_METRICS_ENABLED => Execution, |c: &Config| Some(c.usage_metrics.enabled), |_| None;
    CHRONO_USAGE_RECEIPTS_ENABLED => Execution, |c: &Config| Some(c.usage_metrics.views.receipts_enabled), |_| None;
    CHRONO_USAGE_REPORT_AGGREGATE_PROJECTIONS_ENABLED => Execution, |c: &Config| Some(c.usage_metrics.views.aggregate_projections_enabled), |_| None;
    CHRONO_USAGE_REPORT_VIEWS_ENABLED => Execution, |c: &Config| Some(c.usage_metrics.views.enabled), |_| None;
    CHRONO_USAGE_REPORT_WARMER_ENABLED => Execution, |c: &Config| Some(c.usage_metrics.views.warm_enabled), |_| None;
    CHRONO_USAGE_SIGNED_CURSORS_ENABLED => Execution, |c: &Config| Some(c.features.usage_signed_cursors_enabled), |_| None;
    CHRONO_USAGE_SNAPSHOT_CURSORS_ENABLED => Execution, |c: &Config| Some(c.features.usage_snapshot_cursors_enabled), |_| None;
    CHRONO_USAGE_STRICT_CURSORS_ENABLED => Execution, |c: &Config| Some(c.features.usage_strict_cursors_enabled), |_| None;
    CHRONO_V2_UI_TRANSPORT_ENABLED => Execution, |c: &Config| Some(c.features.v2_ui_transport), |_| None;
    CHRONO_VISITOR_LAUNCH_ADMISSION_ENABLED => Execution, |c: &Config| Some(c.features.visitor_launch_admission), |_| None;
    CHRONO_VISITOR_TWO_SANDBOX_DEFAULTS_ENABLED => Serve, |c: &Config| Some(c.features.visitor_two_sandbox_defaults), |c: &BackendFreeConfig| Some(c.visitor_two_sandbox_defaults);
    CHRONO_WORKSPACE_AUTHORITY_RETRY_ENABLED => Execution, |c: &Config| Some(c.features.workspace_authority_retry), |_| None;
    CHRONO_WORKSPACE_PREPARE_OBSERVATIONS_ENABLED => Execution, |c: &Config| Some(c.features.workspace_prepare_observations), |_| None;
    CHRONO_WORKSPACE_RENEWAL_FENCE_REUSE_ENABLED => Execution, |c: &Config| Some(c.features.workspace_renewal_fence_reuse), |_| None;
    CHRONO_WORK_RETRY_POLICY_ENABLED => Execution, |c: &Config| Some(c.features.work_retry_policy_enabled), |_| None;
}
