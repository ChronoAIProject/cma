use std::cell::RefCell;

use cma_effective_config::StartupMetadata;
use serde_json::Value;

use super::*;

const INCREMENTAL: &str = "CHRONO_AGENT_INCREMENTAL_TEXT_ENABLED";
const CONFIRMED_OPEN_CLOSE: &str = "CHRONO_AGENT_CONFIRMED_OPEN_CLOSE_ENABLED";
const PUBLISHER_REOPEN: &str = "CHRONO_SANDBOX_NATIVE_PUBLISHER_REOPEN_FALLBACK_ENABLED";
const FEATURE_BUNDLE: &str = "CHRONO_FEATURE_SWITCHES";
const MONGO: &str = "CHRONO_MONGODB_URI";

fn decode(recorder: Recorder) -> Value {
    let snapshot = recorder
        .freeze(StartupMetadata::current("unknown").unwrap())
        .unwrap();
    serde_json::from_slice(snapshot.bytes()).unwrap()
}

fn setting<'a>(snapshot: &'a Value, name: &str) -> &'a Value {
    snapshot["settings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == name)
        .unwrap()
}

#[test]
fn execution_uses_the_same_input_order_and_reports_bundle_overrides() {
    for name in [INCREMENTAL, CONFIRMED_OPEN_CLOSE, PUBLISHER_REOPEN] {
        assert_execution_flag_sources(name);
    }
}

fn assert_execution_flag_sources(name: &str) {
    let bundle = format!("{name}=true");
    let disabled_bundle = format!("{name}=false");
    for (overrides, value, origin) in [
        (vec![], false, "default"),
        (vec![(name, "false")], false, "env"),
        (vec![(name, "true")], true, "env"),
        (
            vec![(FEATURE_BUNDLE, bundle.as_str())],
            true,
            "feature_bundle",
        ),
        (
            vec![(FEATURE_BUNDLE, disabled_bundle.as_str())],
            false,
            "feature_bundle",
        ),
        (
            vec![(FEATURE_BUNDLE, bundle.as_str()), (name, "false")],
            false,
            "standalone_override",
        ),
    ] {
        let read_order = RefCell::new(Vec::new());
        let observed_order = RefCell::new(Vec::new());
        let expected = crate::config::test_fixture::with_lookup(&overrides, None, |read| {
            StartupConfig::from_lookup(|name| {
                read_order.borrow_mut().push(name.to_owned());
                read(name)
            })
        })
        .unwrap();
        let (actual, recorder) =
            crate::config::test_fixture::with_lookup(&overrides, None, |read| {
                parse_from(
                    RegisteredLookup::new(|name: &str| {
                        observed_order.borrow_mut().push(name.to_owned());
                        read(name).unwrap().ok_or(VarError::NotPresent)
                    }),
                    Origin::Env,
                )
            })
            .unwrap();
        assert_eq!(read_order.into_inner(), observed_order.into_inner());
        let (StartupConfig::Execution(expected), StartupConfig::Execution(actual)) =
            (expected, actual)
        else {
            panic!("expected execution mode");
        };
        assert_eq!(expected.features, actual.features);
        let snapshot = decode(recorder);
        let row = setting(&snapshot, name);
        assert_eq!(row["state"], "effective", "{name}");
        assert_eq!(row["kind"], "bool", "{name}");
        assert_eq!(row["value"], value, "{name}");
        assert_eq!(row["source"], origin, "{name}");
        if matches!(origin, "feature_bundle" | "standalone_override") {
            assert_eq!(row["bundle"], FEATURE_BUNDLE, "{name}");
            assert_eq!(row["via"], "feature_switches", "{name}");
        } else {
            assert_eq!(row["bundle"], Value::Null, "{name}");
        }
        assert_eq!(setting(&snapshot, MONGO)["value"], "[REDACTED]");
        assert_eq!(snapshot["coverage"]["errors"], serde_json::json!([]));
    }
}

#[test]
fn backend_free_does_not_resolve_sandbox_execution_settings() {
    let (config, recorder) = crate::config::test_fixture::with_lookup(
        &[
            ("CHRONO_SANDBOX_PROVIDER", "none"),
            ("CHRONO_ENVIRONMENT", "development"),
        ],
        None,
        |read| {
            parse_from(
                RegisteredLookup::new(|name: &str| read(name).unwrap().ok_or(VarError::NotPresent)),
                Origin::Default,
            )
        },
    )
    .unwrap();
    assert!(matches!(config, StartupConfig::BackendFree(_)));
    let snapshot = decode(recorder);
    for name in [INCREMENTAL, CONFIRMED_OPEN_CLOSE, PUBLISHER_REOPEN] {
        assert_eq!(
            setting(&snapshot, name)["state"],
            "not_applicable",
            "{name}"
        );
        assert_eq!(setting(&snapshot, name)["value"], Value::Null, "{name}");
    }
    assert_eq!(
        setting(&snapshot, "CHRONO_SANDBOX_PROVIDER")["value"],
        "none"
    );
    assert_eq!(snapshot["coverage"]["errors"], serde_json::json!([]));
}

#[test]
fn malformed_inputs_keep_the_existing_error_and_read_order() {
    for value in ["", " ", "TRUE"] {
        let overrides = [(INCREMENTAL, value)];
        let expected = crate::config::test_fixture::with_lookup(&overrides, None, |read| {
            StartupConfig::from_lookup(read)
        })
        .err()
        .unwrap();

        let actual = crate::config::test_fixture::with_lookup(&overrides, None, |read| {
            parse_from(
                RegisteredLookup::new(|name: &str| read(name).unwrap().ok_or(VarError::NotPresent)),
                Origin::Default,
            )
        })
        .err()
        .unwrap();

        assert_eq!(expected, actual);
    }
}

#[test]
fn binary_reports_all_accepted_feature_bundle_children() {
    let missing: Vec<_> = super::super::feature_switches::children()
        .filter(|name| {
            *name != "CHRONO_IMAGE_MANAGER_RETIREMENT_ENABLED" && Input::lookup(name).is_none()
        })
        .collect();
    assert!(
        missing.is_empty(),
        "unregistered feature bundle children: {missing:?}"
    );
}

#[test]
fn execution_exposes_public_flags_and_scalars_without_hashing_sources() {
    const VIEWS: &str = "CHRONO_USAGE_ALLOCATION_ROLLUPS_ENABLED";
    const RECEIPTS: &str = "CHRONO_USAGE_RECEIPTS_ENABLED";
    const REPORT: &str = "CHRONO_USAGE_METRICS_REPORT_MIB";
    const FRESH: &str = "CHRONO_USAGE_REPORT_FRESH_SECONDS";
    const CPU: &str = "CHRONO_AGENT_MANAGER_SANDBOX_CPU";
    let snapshot = |overrides: &[(&str, &str)]| {
        let (config, recorder) =
            crate::config::test_fixture::with_lookup(overrides, None, |read| {
                parse_from(
                    RegisteredLookup::new(|name: &str| {
                        read(name).unwrap().ok_or(VarError::NotPresent)
                    }),
                    Origin::Default,
                )
            })
            .unwrap();
        assert!(matches!(config, StartupConfig::Execution(_)));
        decode(recorder)
    };
    let defaults = snapshot(&[]);
    let explicit_defaults = snapshot(&[(VIEWS, "false"), (REPORT, "256"), (CPU, "2000m")]);
    let changed_flag = snapshot(&[(VIEWS, "true")]);
    let enabled_receipts = snapshot(&[(RECEIPTS, "true")]);
    let changed_number = snapshot(&[(REPORT, "128"), (FRESH, "60")]);
    assert_eq!(
        defaults["effective_hash"],
        explicit_defaults["effective_hash"]
    );
    assert_ne!(defaults["effective_hash"], changed_flag["effective_hash"]);
    assert_ne!(
        defaults["effective_hash"],
        enabled_receipts["effective_hash"]
    );
    assert_ne!(defaults["effective_hash"], changed_number["effective_hash"]);
    for (snapshot, name, kind, value, source) in [
        (&defaults, VIEWS, "bool", Value::from(false), "default"),
        (&changed_flag, VIEWS, "bool", Value::from(true), "env"),
        (&defaults, RECEIPTS, "bool", Value::from(false), "default"),
        (
            &enabled_receipts,
            RECEIPTS,
            "bool",
            Value::from(true),
            "env",
        ),
        (&defaults, REPORT, "integer", Value::from("256"), "default"),
        (
            &changed_number,
            REPORT,
            "integer",
            Value::from("128"),
            "env",
        ),
        (
            &changed_number,
            FRESH,
            "duration_ns",
            Value::from("60000000000"),
            "env",
        ),
        (
            &explicit_defaults,
            CPU,
            "integer",
            Value::from("2000"),
            "env",
        ),
    ] {
        let row = setting(snapshot, name);
        assert_eq!(row["kind"], kind, "{name}");
        assert_eq!(row["redacted"], false, "{name}");
        assert_eq!(row["value"], value, "{name}");
        assert_eq!(row["source"], source, "{name}");
    }
    assert_eq!(setting(&changed_number, MONGO)["value"], "[REDACTED]");
}

#[test]
fn registered_reads_preserve_the_existing_non_unicode_error() {
    let error = crate::config::test_fixture::with_lookup(&[], None, |read| {
        parse_from(
            RegisteredLookup::new(|name: &str| {
                if name == INCREMENTAL {
                    Err(VarError::NotUnicode(std::ffi::OsString::default()))
                } else {
                    read(name).unwrap().ok_or(VarError::NotPresent)
                }
            }),
            Origin::Default,
        )
    })
    .err()
    .unwrap();
    assert_eq!(error, format!("{INCREMENTAL} is not valid Unicode"));
}
