use layer2_core::SubjectId;

use super::super::{BackendFreeConfig, Config, StartupConfig};
use super::runtime_canaries::{agent_catalog, native_config};

const BUNDLE: &str = "CHRONO_FEATURE_SWITCHES";
const OWNER: &str = "synthetic-owner";
const WARM_POOL: &str = "CHRONO_AM_EMPTY_WARM_POOL_STARTUP_ENABLED";
const STARTUP_HEALTH: &str = "CHRONO_AM_STARTUP_HEALTH_SERVING_ENABLED";
const SIGNED: &str = "CHRONO_USAGE_SIGNED_CURSORS_ENABLED";
const STRICT: &str = "CHRONO_USAGE_STRICT_CURSORS_ENABLED";
const SNAPSHOT: &str = "CHRONO_USAGE_SNAPSHOT_CURSORS_ENABLED";
const RETAINED: &str = "CHRONO_RETAINED_RUNTIME_TRANSITIONS_ENABLED";
const RETAINED_OWNERS: &str = "CHRONO_RETAINED_RUNTIME_TRANSITION_OWNERS";
const CREATION: &str = "CHRONO_SANDBOX_CREATION_OUTCOME_LOOKUP_ENABLED";
const NYXID_DEFAULTS: &[(&str, &str)] = &[
    ("CHRONO_AUTH_MODE", "provider"),
    ("CHRONO_NYXID_BASE_URL", "https://identity.example"),
    ("CHRONO_NYXID_PUBLIC_URL", "https://browser.example"),
    ("CHRONO_NYXID_CLIENT_ID", "fixture-client"),
    ("CHRONO_NYXID_CLIENT_SECRET", "fixture-secret"),
    ("CHRONO_NYXID_SERVICE_ID", "cma-service"),
    ("CHRONO_NYXID_PROXY_ISSUER", "https://issuer.example/tenant"),
    ("CHRONO_NYXID_PROXY_JWKS_URL", "http://127.0.0.1:12345/jwks"),
    ("CHRONO_NYXID_PROXY_AUDIENCE", "urn:cma:proxy"),
];

type Switch = (&'static str, fn(&Config) -> bool);

// The approved additions and their expected effective configuration fields.
const SWITCHES: [Switch; 57] = [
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
    ("CHRONO_BINDING_DIAGNOSTICS_ENABLED", |config| {
        config.features.binding_diagnostics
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

const INGRESS: &str = "CHRONO_INGRESS_COORDINATOR_ENABLED";
const INGRESS_BOUNDS: [&str; 4] = [
    "CHRONO_AGENT_LIVE_BUFFER_BUDGET_ENABLED",
    "CHRONO_RUNTIME_JSON_RETENTION_BOUNDS_ENABLED",
    "CHRONO_RUNTIME_PERMISSION_BOUNDS_ENABLED",
    "CHRONO_RUNTIME_RAW_OUTPUT_BOUNDS_ENABLED",
];
const CREATION_DEPLOYMENT: &str = "CHRONO_SANDBOX_CREATION_OUTCOME_DEPLOYMENT";
const CREATION_DAY: &str = "CHRONO_SANDBOX_CREATION_OUTCOME_FIRST_UTC_DAY";

fn native(overrides: &[(&str, &str)]) -> Result<Config, String> {
    let catalog = agent_catalog();
    let owners = serde_json::to_string(&[OWNER]).unwrap();
    let scopes = serde_json::json!([{"principal": OWNER, "admin": false}]).to_string();
    let deployment = "d".repeat(64);
    let epoch = "e".repeat(32);
    let mut settings = vec![
        ("CHRONO_AGENT_MANAGER_REPLICAS_ENABLED", "true"),
        ("CHRONO_AGENT_MANAGER_RELAY_ADDRESS", "http://peer.example"),
        ("CHRONO_CMAEG_BASE_URL", "https://gateway.example"),
        ("CHRONO_CMAEG_PUBLIC_URL", "https://gateway-public.example"),
        ("CHRONO_USAGE_REPORT_VIEW_SCOPES", scopes.as_str()),
        (RETAINED_OWNERS, owners.as_str()),
        (CREATION_DEPLOYMENT, deployment.as_str()),
        ("CHRONO_SANDBOX_CREATION_OUTCOME_EPOCH", epoch.as_str()),
        (CREATION_DAY, "20000"),
    ];
    settings.extend_from_slice(NYXID_DEFAULTS);
    settings.extend_from_slice(overrides);
    native_config(Some(&catalog), &settings)
}

fn backend_free(settings: &[(&str, &str)]) -> Result<Box<BackendFreeConfig>, String> {
    let startup = StartupConfig::from_lookup(|name| {
        Ok(settings
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| *value)
            .or_else(|| {
                NYXID_DEFAULTS
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| *value)
            })
            .or(match name {
                "CHRONO_SANDBOX_PROVIDER" => Some("none"),
                "CHRONO_ENVIRONMENT" => Some("development"),
                "CHRONO_MONGODB_URI" => Some("mongodb://localhost/cma"),
                "CHRONO_DEPLOYMENT_ID" => Some("cma-test"),
                "CHRONO_AUTH_ENCRYPTION_KEY" => {
                    Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")
                }
                _ => None,
            })
            .map(str::to_owned))
    })?;
    match startup {
        StartupConfig::BackendFree(config) => Ok(config),
        StartupConfig::Execution(_) => panic!("fixture must select backend-free startup"),
    }
}

fn all_switches(value: &str) -> Vec<(&'static str, &str)> {
    SWITCHES.iter().map(|(key, _)| (*key, value)).collect()
}

fn bundle(settings: &[(&str, &str)]) -> String {
    settings
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join(",")
}

#[test]
fn all_57_enabled_switches_match_in_native_startup() {
    const SUBJECT: &str = "CHRONO_ACTIVITY_GATEWAY_AUDIT_SUBJECT";
    const MACHINE: &str = "CHRONO_MANAGED_MACHINE_RUNTIME_UPDATES";
    let subject = "synthetic,gateway=actor\"\\é";
    let settings = all_switches("true");
    let mut standalone = settings.clone();
    standalone.extend([
        (SUBJECT, subject),
        (MACHINE, "all"),
        (INGRESS, "true"),
        ("CHRONO_V2_UI_TRANSPORT_ENABLED", "false"),
    ]);
    let bundled = format!(
        "{},{SUBJECT}={},{MACHINE}=\"all\",{INGRESS}=true,CHRONO_V2_UI_TRANSPORT_ENABLED=false",
        bundle(&settings),
        serde_json::to_string(subject).unwrap(),
    );
    let standalone = native(&standalone).unwrap();
    let bundled = native(&[(BUNDLE, &bundled)]).unwrap();
    assert_eq!(bundled.features, standalone.features);
    assert_eq!(bundled.runtime, standalone.runtime);
    assert_eq!(bundled.gateway, standalone.gateway);
    assert_eq!(
        bundled.agent_manager_replicas,
        standalone.agent_manager_replicas
    );
    assert_eq!(bundled.control_admission, standalone.control_admission);
    assert_eq!(bundled.rate_limits, standalone.rate_limits);
    let creation = |config: &Config| {
        let outcome = config.creation_outcomes.as_ref().unwrap();
        (
            outcome.deployment.clone(),
            outcome.epoch.clone(),
            outcome.first_day,
            outcome.legacy_custody,
            outcome.terminal_settlement,
            outcome.validation_settlement,
        )
    };
    assert_eq!(creation(&bundled), creation(&standalone));
    assert_eq!(
        bundled.activity_gateway_audit_subject,
        standalone.activity_gateway_audit_subject
    );
    assert_eq!(
        bundled
            .activity_gateway_audit_subject
            .as_ref()
            .unwrap()
            .as_str(),
        subject
    );
    assert_eq!(bundled.features.managed_machine_updates.mode(), "all");
    assert!(bundled.features.coordinated_ingress);
    assert!(!bundled.features.v2_ui_transport);
    for (key, effective) in SWITCHES {
        assert!(effective(&bundled), "bundled {key}");
        assert!(effective(&standalone), "standalone {key}");
    }
}

#[test]
fn every_switch_preserves_explicit_values_and_standalone_precedence() {
    for (key, effective) in SWITCHES {
        let mut standalone = all_switches("true");
        standalone.retain(|(name, _)| {
            *name != key
                && !(key == STARTUP_HEALTH && *name == WARM_POOL)
                && !(key == SIGNED && *name == STRICT)
        });
        standalone.push((key, "false"));
        let bundled_off = bundle(&standalone);
        assert!(
            !effective(&native(&standalone).unwrap_or_else(|error| panic!("{key}: {error}"))),
            "standalone {key}"
        );
        assert!(
            !effective(&native(&[(BUNDLE, &bundled_off)]).unwrap()),
            "bundled {key}"
        );

        standalone.last_mut().unwrap().1 = "true";
        let bundled_on = bundle(&standalone);
        assert!(
            effective(&native(&[(BUNDLE, &bundled_off), (key, "true")]).unwrap()),
            "true override of {key}"
        );
        assert!(
            !effective(&native(&[(BUNDLE, &bundled_on), (key, "false")]).unwrap()),
            "false override of {key}"
        );

        standalone.last_mut().unwrap().1 = "invalid";
        let error = native(&standalone).unwrap_err();
        assert!(error.contains(key), "{key}: {error}");
        assert_eq!(
            native(&[(BUNDLE, &bundled_on), (key, "invalid")]).unwrap_err(),
            error,
            "{key}"
        );
    }
}

#[test]
fn backend_free_startup_preserves_nyxid_and_its_rate_limits() {
    let read = [
        (
            "CHRONO_NYXID_PROXY_ENABLED",
            (|config: &BackendFreeConfig| config.nyxid_proxy) as fn(&BackendFreeConfig) -> bool,
        ),
        (
            "CHRONO_NYXID_RESOURCE_REQUEST_ENABLED",
            |config: &BackendFreeConfig| config.nyxid_resource_request,
        ),
        (
            "CHRONO_SERVER_RATE_ANONYMOUS_PUBLIC_ENABLED",
            |config: &BackendFreeConfig| config.rate_limits.anonymous_public.enabled,
        ),
    ];
    for (value, expected) in [("true", true), ("false", false)] {
        let settings = all_switches(value);
        let bundled = bundle(&settings);
        let standalone = backend_free(&settings).unwrap_or_else(|error| panic!("{error}"));
        let bundled = backend_free(&[(BUNDLE, &bundled)]).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(bundled.rate_limits, standalone.rate_limits);
        for (key, effective) in read {
            assert_eq!(effective(&standalone), expected, "standalone {key}");
            assert_eq!(effective(&bundled), expected, "bundled {key}");
        }
    }
}

#[path = "feature_bundle_validation_tests.rs"]
mod validation_tests;
