use std::cell::RefCell;

use cma_effective_config::StartupMetadata;
use serde_json::Value;

use super::*;

const INCREMENTAL: &str = "CHRONO_AGENT_INCREMENTAL_TEXT_ENABLED";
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
    let bundle = format!("{INCREMENTAL}=true");
    for (overrides, value, origin) in [
        (vec![], false, "default"),
        (vec![(INCREMENTAL, "true")], true, "env"),
        (
            vec![(FEATURE_BUNDLE, bundle.as_str())],
            true,
            "feature_bundle",
        ),
        (
            vec![(FEATURE_BUNDLE, bundle.as_str()), (INCREMENTAL, "false")],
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
        assert_eq!(setting(&snapshot, INCREMENTAL)["value"], value);
        assert_eq!(setting(&snapshot, INCREMENTAL)["source"], origin);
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
    assert_eq!(setting(&snapshot, INCREMENTAL)["state"], "not_applicable");
    assert_eq!(setting(&snapshot, INCREMENTAL)["value"], Value::Null);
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
    assert!(super::super::feature_switches::children()
        .all(|name| name == "CHRONO_IMAGE_MANAGER_RETIREMENT_ENABLED"
            || Input::lookup(name).is_some()));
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
