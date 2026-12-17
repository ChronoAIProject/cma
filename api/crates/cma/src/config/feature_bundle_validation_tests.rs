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
fn retired_warm_pool_keys_do_not_affect_v2_startup() {
    let pointer = [
        ("CHRONO_ENVIRONMENT", "staging"),
        ("CHRONO_RUNTIME_POINTER_ENABLED", "true"),
        (
            "CHRONO_RUNTIME_POINTER",
            "ghcr.io/chronoaiproject/cma-runtime:staging-current",
        ),
        (
            "CHRONO_MACHINE_RUNTIME_POINTER",
            "ghcr.io/chronoaiproject/cma-runtime-omarchy:staging-current",
        ),
        (
            "CHRONO_RUNTIME_POINTER_CUTOVER_EPOCH",
            "11111111-2222-4333-8444-555555555555",
        ),
        ("CHRONO_AM_STARTUP_HEALTH_SERVING_ENABLED", "false"),
    ];
    let canonical = native(&pointer).unwrap();
    assert!(!canonical.features.am_startup_health_serving);
    assert_eq!(canonical.runtime.native_prepared_target, 2);
    assert_eq!(canonical.runtime.native_machine_prepared_target, 1);
    assert!(canonical
        .runtime
        .runtime_pointer
        .as_ref()
        .unwrap()
        .cutover_epoch()
        .is_some());

    for (name, value) in [
        (WARM_POOL, "true"),
        (COLD_POOL, "true"),
        (WARM_POOL, "false"),
        (COLD_POOL, "false"),
    ] {
        let old_bundle = bundle(&[(name, value)]);
        let mut rolling = pointer.to_vec();
        rolling.push((BUNDLE, &old_bundle));
        let parsed = native(&rolling).unwrap();
        assert_eq!(parsed.features, canonical.features);
        assert_eq!(parsed.runtime, canonical.runtime);
        let invalid = bundle(&[(name, "yes")]);
        let mut bad_bundle = pointer.to_vec();
        bad_bundle.push((BUNDLE, &invalid));
        assert!(native(&bad_bundle).unwrap_err().contains(name));
    }

    let old_bundle = bundle(&[(WARM_POOL, "true"), (COLD_POOL, "true")]);
    let mut rolling = pointer.to_vec();
    rolling.extend([
        ("CHRONO_FEATURE_SWITCHES_1", old_bundle.as_str()),
        ("CHRONO_NATIVE_STANDARD_POOL_PREWARM_IMAGE", "old-agent:tag"),
        (
            "CHRONO_NATIVE_MACHINE_POOL_PREWARM_IMAGE",
            "old-machine:tag",
        ),
        ("CHRONO_NATIVE_POOL_PREWARM_GENERATION", "invalid"),
        ("CHRONO_NATIVE_POOL_CREATE_CUTOVER_EPOCH", "invalid"),
        ("CHRONO_NATIVE_POOL_DISPATCH_AUDIT_PRINCIPAL", ""),
        ("CHRONO_NATIVE_POOL_DISPATCH_MARKER_ENABLED", "true"),
    ]);
    let parsed = native(&rolling).unwrap();
    assert_eq!(parsed.features, canonical.features);
    assert_eq!(parsed.runtime, canonical.runtime);
}

#[test]
fn startup_preserves_dependency_validation() {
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
fn two_numbered_parts_preserve_all_effective_values_above_one_part_limit() {
    let settings = all_switches("true");
    let (first, second) = settings.split_at(settings.len() / 2);
    // Exercise a 6 KiB payload using all supported switches and allowed whitespace.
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
