use super::*;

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
fn two_numbered_parts_preserve_all_57_effective_values_above_one_part_limit() {
    let settings = all_switches("true");
    let (first, second) = settings.split_at(settings.len() / 2);
    // Exercise a 6 KiB payload using the original 57 switches and allowed whitespace.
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
