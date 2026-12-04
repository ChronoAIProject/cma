#[path = "feature_bundle_switch_cases_tests.rs"]
mod switch_cases;
use switch_cases::SWITCHES;

use super::super::{feature_switches, BackendFreeConfig, Config, FeatureFlags, StartupConfig};
use super::runtime_canaries::{agent_catalog, native_config};

const BUNDLE: &str = "CHRONO_FEATURE_SWITCHES";
const CONTEXT_LOOKUP: &str = "CHRONO_CMAEG_RETAINED_CONTEXT_LOOKUP_ENABLED";
const OWNER: &str = "synthetic-owner";
const WARM_POOL: &str = "CHRONO_AM_EMPTY_WARM_POOL_STARTUP_ENABLED";
const STARTUP_HEALTH: &str = "CHRONO_AM_STARTUP_HEALTH_SERVING_ENABLED";
const SIGNED: &str = "CHRONO_USAGE_SIGNED_CURSORS_ENABLED";
const STRICT: &str = "CHRONO_USAGE_STRICT_CURSORS_ENABLED";
const SNAPSHOT: &str = "CHRONO_USAGE_SNAPSHOT_CURSORS_ENABLED";
const RETAINED: &str = "CHRONO_RETAINED_RUNTIME_TRANSITIONS_ENABLED";
const RETAINED_OWNERS: &str = "CHRONO_RETAINED_RUNTIME_TRANSITION_OWNERS";
const CREATION: &str = "CHRONO_SANDBOX_CREATION_OUTCOME_LOOKUP_ENABLED";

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
    settings.extend_from_slice(overrides);
    native_config(Some(&catalog), &settings)
}

fn backend_free(settings: &[(&str, &str)]) -> Result<Box<BackendFreeConfig>, String> {
    let startup = StartupConfig::from_lookup(|name| {
        Ok(settings
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| *value)
            .or(match name {
                "CHRONO_SANDBOX_PROVIDER" => Some("none"),
                "CHRONO_ENVIRONMENT" => Some("development"),
                "CHRONO_AUTH_MODE" => Some("trusted"),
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
fn supported_switches_match_in_native_startup() {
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

fn assert_same_error(
    settings: &[(&str, &str)],
    standalone_context: &[(&str, &str)],
    expected: &str,
) {
    let mut standalone = standalone_context.to_vec();
    standalone.extend_from_slice(settings);
    let bundle = bundle(settings);
    let mut bundled = standalone_context.to_vec();
    bundled.push((BUNDLE, &bundle));
    let error = native(&standalone).unwrap_err();
    assert!(error.contains(expected), "{error}");
    assert_eq!(native(&bundled).unwrap_err(), error);
}

#[test]
fn startup_preserves_dependency_validation() {
    assert_same_error(&[(WARM_POOL, "true")], &[], STARTUP_HEALTH);
    assert_same_error(
        &[(WARM_POOL, "true"), (STARTUP_HEALTH, "false")],
        &[],
        STARTUP_HEALTH,
    );

    for missing in INGRESS_BOUNDS {
        let mut settings = vec![(INGRESS, "true")];
        settings.extend(
            INGRESS_BOUNDS
                .into_iter()
                .filter(|name| *name != missing)
                .map(|name| (name, "true")),
        );
        assert_same_error(&settings, &[], "requires JSON retention");
        settings.push((missing, "false"));
        assert_same_error(&settings, &[], "requires JSON retention");
    }
    assert_same_error(&[(STRICT, "true")], &[], SIGNED);
    assert_same_error(&[(SNAPSHOT, "true"), (SIGNED, "false")], &[], SIGNED);
    assert_same_error(
        &[(RETAINED, "true")],
        &[(RETAINED_OWNERS, "[]")],
        "a catalog and an owner scope",
    );
    assert_same_error(
        &[(RETAINED, "true")],
        &[(RETAINED_OWNERS, "[true]")],
        RETAINED_OWNERS,
    );
    assert_same_error(
        &[(RETAINED, "true")],
        &[("CHRONO_RUNTIME_CANARY_RELEASES", "[]")],
        "a catalog and an owner scope",
    );
    assert_same_error(
        &[(CREATION, "true")],
        &[(CREATION_DEPLOYMENT, "")],
        CREATION_DEPLOYMENT,
    );
    assert_same_error(&[(CREATION, "true")], &[(CREATION_DAY, "0")], CREATION_DAY);
}

#[test]
fn retirement_flags_remain_independent_at_startup() {
    let owner_review = "CHRONO_REVIEWED_SANDBOX_RETIREMENT_ENABLED";
    let receipts = "CHRONO_CREDENTIAL_RETIREMENT_RECEIPTS";
    let standalone_context = [(owner_review, "false"), (receipts, "false")];
    let retirement = [
        ("CHRONO_NATIVE_RETIREMENT_CAPTURE_ENABLED", "true"),
        ("CHRONO_NATIVE_RETIREMENT_FINALITY_ENABLED", "true"),
        ("CHRONO_RETIREMENT_REAUTHORIZATION_ENABLED", "true"),
    ];
    let mut standalone = standalone_context.to_vec();
    standalone.extend(retirement);
    let bundle = bundle(&retirement);
    let bundled = native(&[
        standalone_context[0],
        standalone_context[1],
        (BUNDLE, &bundle),
    ])
    .unwrap();
    assert_eq!(bundled.features, native(&standalone).unwrap().features);
    assert!(bundled.features.native_retirement_capture_enabled);
    assert!(bundled.features.native_retirement_finality_enabled);
    assert!(bundled.features.retirement_reauthorization);
    assert!(!bundled.features.reviewed_sandbox_retirement_enabled);
    assert!(!bundled.features.credential_retirement_receipts);
}

#[test]
fn extension_keeps_bundle_validation_and_empty_defaults() {
    let defaults = native(&[]).unwrap();
    let empty = native(&[(BUNDLE, "")]).unwrap();
    assert_eq!(empty.features, defaults.features);
    assert_eq!(empty.runtime, defaults.runtime);
    assert_eq!(empty.rate_limits, defaults.rate_limits);
    for (key, effective) in SWITCHES {
        assert_eq!(effective(&empty), effective(&defaults), "{key}");
    }
    for key in [
        "CHRONO_AGENT_MANAGER_OWNERSHIP_DIAGNOSTICS_ENABLED",
        "CHRONO_MONGO_DIAGNOSTICS_ENABLED",
        "CHRONO_AGENT_MANAGER_REPLICAS_ENABLED",
        "CHRONO_AGENT_SANDBOX_ENABLED",
        "CHRONO_RETAIN_OPENSANDBOX",
        "CHRONO_UNKNOWN_ENABLED",
    ] {
        let bundle = format!("{key}=true");
        assert_eq!(
            native(&[(BUNDLE, &bundle)]).unwrap_err(),
            format!("{BUNDLE} entry 1 has an unsupported switch")
        );
    }
    for bad in ["true,", "TRUE", "1", "\"true\""] {
        let raw = format!("{WARM_POOL}={bad}");
        assert!(native(&[(BUNDLE, &raw)]).unwrap_err().starts_with(BUNDLE));
    }
    let duplicate = format!("{WARM_POOL}=true,{WARM_POOL}=false");
    assert_eq!(
        native(&[(BUNDLE, &duplicate)]).unwrap_err(),
        format!("{BUNDLE} entry 2 repeats {WARM_POOL}")
    );
    let prefix = "CHRONO_ACTIVITY_GATEWAY_AUDIT_SUBJECT=\"";
    let oversized = format!("{prefix}{}\"", "é".repeat(8 * 1024));
    assert!(oversized.chars().count() < 16 * 1024);
    assert_eq!(
        native(&[(BUNDLE, &oversized)]).unwrap_err(),
        format!("{BUNDLE} exceeds 16384 bytes")
    );
}

#[test]
fn retired_context_lookup_accepts_legacy_inputs_without_changing_features() {
    let defaults = native(&[]).unwrap().features;
    for value in ["true", "false", "", "TRUE", "1", "\"true\"", "legacy=value"] {
        let entry = format!("{CONTEXT_LOOKUP}={value}");
        for input in [
            (CONTEXT_LOOKUP, value),
            (BUNDLE, &entry),
            ("CHRONO_FEATURE_SWITCHES_1", &entry),
        ] {
            assert_eq!(native(&[input]).unwrap().features, defaults);
        }
        assert_eq!(
            native(&[(BUNDLE, &entry), (CONTEXT_LOOKUP, "ignored")])
                .unwrap()
                .features,
            defaults
        );
    }
}

#[test]
fn retired_context_lookup_preserves_bundle_refusals() {
    const FIRST: &str = "CHRONO_FEATURE_SWITCHES_1";
    const SECOND: &str = "CHRONO_FEATURE_SWITCHES_2";
    let enabled = format!("{CONTEXT_LOOKUP}=true");
    let discarded = format!("{CONTEXT_LOOKUP}=ignored");
    for source in [BUNDLE, FIRST] {
        assert_eq!(
            native(&[(source, CONTEXT_LOOKUP)]).unwrap_err(),
            format!("{source} entry 1 must be a key=value pair")
        );
        assert_eq!(
            native(&[(source, &format!("{enabled},"))]).unwrap_err(),
            format!("{source} entry 2 must be a key=value pair")
        );
        assert_eq!(
            native(&[(source, &format!("{enabled},{discarded}"))]).unwrap_err(),
            format!("{source} entry 2 repeats {CONTEXT_LOOKUP}")
        );
        assert_eq!(
            native(&[(source, &enabled), (SECOND, &discarded)]).unwrap_err(),
            format!("{CONTEXT_LOOKUP} appears in both {source} and {SECOND}")
        );
    }
    assert_eq!(
        native(&[(FIRST, &enabled), (CONTEXT_LOOKUP, "false")]).unwrap_err(),
        format!(
            "{CONTEXT_LOOKUP} appears in both {FIRST} and standalone variable {CONTEXT_LOOKUP}"
        )
    );
    for (source, limit) in [(BUNDLE, 16384), (FIRST, 4096)] {
        let oversized = format!("{enabled}{}", " ".repeat(limit));
        assert_eq!(
            native(&[(source, &oversized)]).unwrap_err(),
            format!("{source} exceeds {limit} bytes")
        );
    }
}

#[test]
fn retired_context_lookup_never_reads_the_standalone_value() {
    const FIRST: &str = "CHRONO_FEATURE_SWITCHES_1";
    let bundle = format!("{CONTEXT_LOOKUP}=ignored");
    let checked_lookup = |part| {
        let bundle = &bundle;
        move |key: &str| {
            assert_ne!(key, CONTEXT_LOOKUP, "retired value requested");
            Ok((key == FIRST && part).then(|| bundle.clone()))
        }
    };
    let mut lookup =
        feature_switches::with_bundle(checked_lookup(false), [CONTEXT_LOOKUP.to_owned()]).unwrap();
    FeatureFlags::from_lookup(&mut lookup).unwrap();

    let conflict = feature_switches::with_bundle(
        checked_lookup(true),
        [FIRST.to_owned(), CONTEXT_LOOKUP.to_owned()],
    );
    assert_eq!(
        conflict.err().unwrap(),
        format!(
            "{CONTEXT_LOOKUP} appears in both {FIRST} and standalone variable {CONTEXT_LOOKUP}"
        )
    );
}

#[test]
fn two_numbered_parts_preserve_effective_values_above_one_part_limit() {
    let settings = all_switches("true");
    let (first, second) = settings.split_at(settings.len() / 2);
    // Exercise a 6 KiB payload using the supported switches and allowed whitespace.
    let first = format!("{:<3072}", bundle(first));
    let second = format!("{:<3072}", bundle(second));
    assert_eq!(first.len(), 3072);
    assert_eq!(second.len(), 3072);

    let standalone = native(&settings).unwrap();
    let split = native(&[
        ("CHRONO_FEATURE_SWITCHES_2", &second),
        ("CHRONO_FEATURE_SWITCHES_1", &first),
    ])
    .unwrap();
    assert_eq!(split.features, standalone.features);
    for (key, effective) in SWITCHES {
        assert!(effective(&standalone), "standalone {key}");
        assert_eq!(effective(&split), effective(&standalone), "numbered {key}");
    }
}
