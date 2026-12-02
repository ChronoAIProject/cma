use std::cell::RefCell;

use cma_effective_config::StartupMetadata;
use serde_json::Value;

use super::*;

const INCREMENTAL: &str = "CHRONO_AGENT_INCREMENTAL_TEXT_ENABLED";
const CONFIRMED_OPEN_CLOSE: &str = "CHRONO_AGENT_CONFIRMED_OPEN_CLOSE_ENABLED";
const PUBLISHER_REOPEN: &str = "CHRONO_SANDBOX_NATIVE_PUBLISHER_REOPEN_FALLBACK_ENABLED";
const FEATURE_BUNDLE: &str = "CHRONO_FEATURE_SWITCHES";
const MONGO: &str = "CHRONO_MONGODB_URI";

pub(super) fn decode(recorder: Recorder) -> Value {
    let snapshot = recorder
        .freeze(StartupMetadata::current("unknown").unwrap())
        .unwrap();
    serde_json::from_slice(snapshot.bytes()).unwrap()
}

pub(super) fn setting<'a>(snapshot: &'a Value, name: &str) -> &'a Value {
    snapshot["settings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == name)
        .unwrap()
}

fn assert_incomplete(snapshot: &Value) {
    assert_eq!(snapshot["hash_complete"], false);
    let diagnostics = setting(snapshot, "CHRONO_MONGO_DIAGNOSTICS_ENABLED");
    assert_eq!(diagnostics["state"], "deferred");
    assert_eq!(diagnostics["reason"], "missing_observation");
    assert_eq!(diagnostics["source"], Value::Null);
    assert!(snapshot["coverage"]["errors"]
        .as_array()
        .is_some_and(|errors| !errors.is_empty()));
}

#[test]
fn unobserved_runtime_proof_inputs_have_missing_observation_and_fixed_redaction() {
    let (_, recorder) = crate::config::test_fixture::with_lookup(&[], None, |read| {
        parse_from(
            RegisteredLookup::new(|name: &str| {
                assert!(!matches!(
                    name,
                    "CHRONO_AM_POD_UID"
                        | "CHRONO_AM_BUILD_DIGEST"
                        | "CHRONO_RUNTIME_POINTER_PROOF_SIGNING_KEY"
                ));
                read(name).unwrap().ok_or(VarError::NotPresent)
            }),
            Origin::Default,
        )
    })
    .unwrap();
    let snapshot = decode(recorder);
    assert_incomplete(&snapshot);
    for name in [
        "CHRONO_AM_POD_UID",
        "CHRONO_AM_BUILD_DIGEST",
        "CHRONO_RUNTIME_POINTER_PROOF_SIGNING_KEY",
    ] {
        let row = setting(&snapshot, name);
        assert_eq!(row["state"], "deferred");
        assert_eq!(row["reason"], "missing_observation");
        assert_eq!(row["source"], Value::Null);
        assert_eq!(row["value"], "[REDACTED]");
    }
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
        assert_incomplete(&snapshot);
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
    assert_incomplete(&snapshot);
}

#[test]
fn malformed_inputs_keep_the_existing_error_and_read_order() {
    for value in ["", " ", "TRUE"] {
        let overrides = [(INCREMENTAL, value)];
        let expected_reads = RefCell::new(Vec::new());
        let actual_reads = RefCell::new(Vec::new());
        let expected = crate::config::test_fixture::with_lookup(&overrides, None, |read| {
            StartupConfig::from_lookup(|name| {
                expected_reads.borrow_mut().push(name.to_owned());
                read(name)
            })
        })
        .err()
        .unwrap();

        let actual = crate::config::test_fixture::with_lookup(&overrides, None, |read| {
            parse_from(
                RegisteredLookup::new(|name: &str| {
                    actual_reads.borrow_mut().push(name.to_owned());
                    read(name).unwrap().ok_or(VarError::NotPresent)
                }),
                Origin::Default,
            )
        })
        .err()
        .unwrap();

        assert_eq!(expected, actual);
        assert_eq!(expected_reads.into_inner(), actual_reads.into_inner());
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
    const READ_ONLY: &str = "CHRONO_RESPONSE_INPUT_RECEIPT_READ_ONLY_ENABLED";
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
    let read_only_receipts = snapshot(&[(READ_ONLY, "true")]);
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
        (&defaults, READ_ONLY, "bool", Value::from(false), "default"),
        (
            &read_only_receipts,
            READ_ONLY,
            "bool",
            Value::from(true),
            "env",
        ),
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

#[test]
fn numbered_bundles_preserve_read_order_errors_and_sources() {
    let part = "CHRONO_FEATURE_SWITCHES_2";
    let bundle = format!("{INCREMENTAL}=true");
    for standalone in [None, Some("false")] {
        let mut overrides = vec![(part, bundle.as_str())];
        if let Some(value) = standalone {
            overrides.push((INCREMENTAL, value));
        }
        let names = [part.to_owned()];
        let expected_reads = RefCell::new(Vec::new());
        let actual_reads = RefCell::new(Vec::new());
        let expected = crate::config::test_fixture::with_lookup(&overrides, None, |read| {
            StartupConfig::from_lookup_with_names(
                |name| {
                    expected_reads.borrow_mut().push(name.to_owned());
                    read(name)
                },
                names.clone(),
            )
        });
        let actual = crate::config::test_fixture::with_lookup(&overrides, None, |read| {
            parse_with_names(
                CapturedInput::new(RegisteredLookup::new(|name: &str| {
                    actual_reads.borrow_mut().push(name.to_owned());
                    read(name).unwrap().ok_or(VarError::NotPresent)
                })),
                names,
                Origin::Default,
            )
        });
        assert_eq!(expected_reads.into_inner(), actual_reads.into_inner());
        if standalone.is_some() {
            assert_eq!(expected.err().unwrap(), actual.err().unwrap());
            continue;
        }
        let (StartupConfig::Execution(expected), (StartupConfig::Execution(actual), recorder)) =
            (expected.unwrap(), actual.unwrap())
        else {
            panic!("expected execution mode");
        };
        assert_eq!(expected.features, actual.features);
        let snapshot = decode(recorder);
        let flag = setting(&snapshot, INCREMENTAL);
        assert_eq!(flag["source"], "feature_bundle");
        assert_eq!(flag["value"], true);
        let parts = setting(&snapshot, "bundle.feature_switches.parts");
        assert_eq!(parts["value"], "[REDACTED]");
        assert_eq!(parts["source"], "env");
        assert!(!snapshot.to_string().contains(part));
    }
}

#[test]
fn dynamic_billing_credentials_keep_the_original_lookup_and_use_fixed_slots() {
    const ID: &str = "FIXTURE_CLIENT_ID";
    const SECRET: &str = "FIXTURE_CLIENT_SECRET";
    let bundle = format!("{INCREMENTAL}=true");
    for (reference, value) in [(SECRET, Some("synthetic credential")), (INCREMENTAL, None)] {
        let mut overrides = vec![
            ("CHRONO_NYXID_SANDBOX_BILLING_ENABLED", "true"),
            (
                "CHRONO_NYXID_SANDBOX_BILLING_BASE_URL",
                "https://billing.example.test",
            ),
            (
                "CHRONO_NYXID_SANDBOX_BILLING_PRODUCER_ID",
                "00000000-0000-4000-8000-000000000001",
            ),
            ("CHRONO_NYXID_SANDBOX_BILLING_CLIENT_ID_REF", ID),
            ("CHRONO_NYXID_SANDBOX_BILLING_CLIENT_SECRET_REF", reference),
            (ID, "synthetic identity"),
            (FEATURE_BUNDLE, bundle.as_str()),
        ];
        if let Some(value) = value {
            overrides.push((reference, value));
        }
        for removed in [None, Some(ID)] {
            let expected_reads = RefCell::new(Vec::new());
            let actual_reads = RefCell::new(Vec::new());
            let expected = crate::config::test_fixture::with_lookup(&overrides, removed, |read| {
                StartupConfig::from_lookup(|name| {
                    expected_reads.borrow_mut().push(name.to_owned());
                    read(name)
                })
            });
            let actual = crate::config::test_fixture::with_lookup(&overrides, removed, |read| {
                parse_from(
                    RegisteredLookup::new(|name: &str| {
                        actual_reads.borrow_mut().push(name.to_owned());
                        read(name).unwrap().ok_or(VarError::NotPresent)
                    }),
                    Origin::Default,
                )
            });
            assert_eq!(expected_reads.into_inner(), actual_reads.into_inner());
            if removed.is_some() {
                assert_eq!(expected.err().unwrap(), actual.err().unwrap());
                continue;
            }
            let (StartupConfig::Execution(expected), (StartupConfig::Execution(actual), recorder)) =
                (expected.unwrap(), actual.unwrap())
            else {
                panic!("expected execution mode");
            };
            assert_eq!(
                expected.sandbox_billing.unwrap().client_credentials,
                actual.sandbox_billing.unwrap().client_credentials
            );
            let snapshot = decode(recorder);
            for slot in [
                "producer.funding.client_id",
                "producer.funding.client_secret",
            ] {
                let row = setting(&snapshot, slot);
                assert_eq!(row["value"], "[REDACTED]");
                assert_eq!(row["state"], "effective");
            }
            let serialized = snapshot.to_string();
            for secret in [ID, SECRET, "synthetic identity", "synthetic credential"] {
                assert!(!serialized.contains(secret));
            }
        }
    }
}
