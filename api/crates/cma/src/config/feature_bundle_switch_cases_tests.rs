use layer2_core::SubjectId;

use super::{Config, OWNER};

type Switch = (&'static str, fn(&Config) -> bool);

// The approved additions and their expected effective configuration fields.
pub(super) const SWITCHES: [Switch; 56] = [
    ("CHRONO_ADMIN_RUNTIME_INVENTORY_ENABLED", |config| {
        config.features.admin_runtime_inventory
    }),
    ("CHRONO_AGENT_CLEANUP_CONTINUATION_ENABLED", |config| {
        config.features.cleanup_continuation_enabled
    }),
    ("CHRONO_AGENT_CONTROL_ADMISSION_ENABLED", |config| {
        config.control_admission.enabled
    }),
    ("CHRONO_AGENT_EVENT_STREAM_WAKE_ENABLED", |config| {
        config.features.agent_event_stream_wake
    }),
    (
        "CHRONO_AGENT_FILE_PREVIEW_PEER_IDENTITY_ENABLED",
        |config| config.features.agent_file_preview_peer_identity,
    ),
    ("CHRONO_AGENT_INSPECTION_PARKING_ENABLED", |config| {
        config.features.agent_inspection_parking
    }),
    ("CHRONO_AGENT_LIVE_BUFFER_BUDGET_ENABLED", |config| {
        config.features.bounded_live_fragments
    }),
    ("CHRONO_AGENT_OWNERSHIP_RETRY_HINT_ENABLED", |config| {
        config.features.ownership_retry_hints_enabled
    }),
    ("CHRONO_AGENT_OWNER_STOP_SETTLEMENT_ENABLED", |config| {
        config.features.owner_stop_settlement_enabled
    }),
    ("CHRONO_AGENT_PARENT_NOT_READY_PACING_ENABLED", |config| {
        config.features.parent_not_ready_pacing_enabled
    }),
    (
        "CHRONO_AGENT_RECONCILIATION_DEFER_FOREIGN_OWNERSHIP_ENABLED",
        |config| {
            config
                .agent_manager_replicas
                .as_ref()
                .unwrap()
                .defer_foreign_reconciliation
        },
    ),
    (
        "CHRONO_AGENT_RECONCILIATION_EVENT_DRIVEN_ENABLED",
        |config| config.features.event_driven_reconciliation,
    ),
    ("CHRONO_AGENT_RECONCILIATION_RESUME_ENABLED", |config| {
        config.features.resume_agent_reconciliation
    }),
    (
        "CHRONO_AGENT_RECONCILIATION_SKIP_INELIGIBLE_OWNERSHIP_ENABLED",
        |config| {
            config
                .agent_manager_replicas
                .as_ref()
                .unwrap()
                .skip_ineligible_reconciliation
        },
    ),
    ("CHRONO_AGENT_USAGE_BOUNDED_READS_ENABLED", |config| {
        config.features.bounded_usage_reads
    }),
    ("CHRONO_AGUI_BOUNDED_REPLAY_ENABLED", |config| {
        config.features.agui_bounded_replay
    }),
    ("CHRONO_AM_EMPTY_WARM_POOL_STARTUP_ENABLED", |config| {
        config.features.am_empty_warm_pool_startup
    }),
    ("CHRONO_AM_STARTUP_HEALTH_SERVING_ENABLED", |config| {
        config.features.am_startup_health_serving
    }),
    ("CHRONO_BINDING_CONVERSATION_RESET_ENABLED", |config| {
        config.gateway.as_ref().unwrap().conversation_reset_enabled
    }),
    ("CHRONO_BOUNDED_INACTIVITY_LEGACY_LOG_ENABLED", |config| {
        config.features.bounded_inactivity_legacy_log
    }),
    ("CHRONO_CMAEG_BINDING_PREPARATION_ENABLED", |config| {
        config.gateway.as_ref().unwrap().binding_preparation_enabled
    }),
    ("CHRONO_CMAEG_RETAINED_CONTEXT_LOOKUP_ENABLED", |config| {
        config.features.retained_context_lookup
    }),
    ("CHRONO_COMMAND_CANCEL_WAKE_ENABLED", |config| {
        config.features.command_cancel_wake
    }),
    ("CHRONO_EMPTY_DISCOVERY_COALESCING_ENABLED", |config| {
        config.features.empty_discovery
    }),
    ("CHRONO_ERASURE_RETAIN_LEGAL_CONSENTS", |config| {
        config.retain_legal_consents
    }),
    ("CHRONO_FIXED_PIN_COLD_POOL_DISCOVERY_ENABLED", |config| {
        config.features.fixed_pin_cold_pool_discovery
    }),
    ("CHRONO_NATIVE_RETIREMENT_CAPTURE_ENABLED", |config| {
        config.features.native_retirement_capture_enabled
    }),
    ("CHRONO_NATIVE_RETIREMENT_FINALITY_ENABLED", |config| {
        config.features.native_retirement_finality_enabled
    }),
    ("CHRONO_NYXID_PROXY_ENABLED", |config| {
        config.features.nyxid_proxy
    }),
    ("CHRONO_NYXID_RESOURCE_REQUEST_ENABLED", |config| {
        config.features.nyxid_resource_request
    }),
    (
        "CHRONO_RECEIVER_HOUSEKEEPING_CONTAINMENT_ENABLED",
        |config| config.features.receiver_housekeeping_containment,
    ),
    ("CHRONO_RETAINED_RUNTIME_TRANSITIONS_ENABLED", |config| {
        config
            .runtime
            .retained_runtime_writes
            .allows(&SubjectId::new(OWNER))
    }),
    ("CHRONO_RETIREMENT_REAUTHORIZATION_ENABLED", |config| {
        config.features.retirement_reauthorization
    }),
    ("CHRONO_RUNTIME_JSON_RETENTION_BOUNDS_ENABLED", |config| {
        config.features.retained_json
    }),
    ("CHRONO_RUNTIME_LOSS_BOUNDED_PROOF_ENABLED", |config| {
        config.features.runtime_loss_bounded_proof_enabled
    }),
    ("CHRONO_RUNTIME_OUTPUT_JSON_BUDGET_ENABLED", |config| {
        config.features.output_json_budget
    }),
    ("CHRONO_RUNTIME_PERMISSION_BOUNDS_ENABLED", |config| {
        config.features.bounded_permission_state
    }),
    ("CHRONO_RUNTIME_RAW_OUTPUT_BOUNDS_ENABLED", |config| {
        config.features.bounded_raw_output
    }),
    ("CHRONO_RUNTIME_SHARED_OUTPUT_ENABLED", |config| {
        config.features.shared_runtime_output
    }),
    (
        "CHRONO_RUNTIME_UPDATE_REOPEN_OUTPUT_REFUSAL_ENABLED",
        |config| config.features.reopen_output_refusal_enabled,
    ),
    ("CHRONO_SANDBOX_BINDING_HOLD_METRICS_ENABLED", |config| {
        config.features.sandbox_binding_hold_metrics
    }),
    ("CHRONO_SANDBOX_CREATION_OUTCOME_LOOKUP_ENABLED", |config| {
        config.creation_outcomes.is_some()
    }),
    ("CHRONO_SANDBOX_NATIVE_CREATE_RETRY_ENABLED", |config| {
        config.features.native_create_retry_enabled
    }),
    ("CHRONO_SANDBOX_PROFILE_READABILITY_ENABLED", |config| {
        config.features.sandbox_profile_readability
    }),
    ("CHRONO_SANDBOX_RUNTIME_STARTUP_BREAKER_ENABLED", |config| {
        config
            .runtime
            .agent_sandbox
            .as_ref()
            .unwrap()
            .runtime_startup_breaker_enabled
    }),
    ("CHRONO_SERVER_RATE_ANONYMOUS_PUBLIC_ENABLED", |config| {
        config.rate_limits.anonymous_public.enabled
    }),
    ("CHRONO_STALE_TURN_RECONCILIATION_ENABLED", |config| {
        config.features.stale_turn_reconciliation
    }),
    ("CHRONO_STARTUP_NATIVE_HOME_HOLD_ENABLED", |config| {
        config.features.startup_native_home_hold_enabled
    }),
    ("CHRONO_TRIGGER_COMMAND_ADMISSION_ENABLED", |config| {
        config.features.trigger_command_admission
    }),
    ("CHRONO_USAGE_ALLOCATION_ROLLUPS_ENABLED", |config| {
        config.usage_metrics.views.allocation_rollups_enabled
    }),
    (
        "CHRONO_USAGE_REPORT_AGGREGATE_PROJECTIONS_ENABLED",
        |config| config.usage_metrics.views.aggregate_projections_enabled,
    ),
    ("CHRONO_USAGE_REPORT_VIEWS_ENABLED", |config| {
        config.usage_metrics.views.enabled
    }),
    ("CHRONO_USAGE_SIGNED_CURSORS_ENABLED", |config| {
        config.features.usage_signed_cursors_enabled
    }),
    ("CHRONO_USAGE_STRICT_CURSORS_ENABLED", |config| {
        config.features.usage_strict_cursors_enabled
    }),
    ("CHRONO_VISITOR_LAUNCH_ADMISSION_ENABLED", |config| {
        config.features.visitor_launch_admission
    }),
    ("CHRONO_WORK_RETRY_POLICY_ENABLED", |config| {
        config.features.work_retry_policy_enabled
    }),
];
