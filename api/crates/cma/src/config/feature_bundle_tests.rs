use super::configured;
use layer2_core::SandboxId;

const BUNDLE: &str = "CHRONO_FEATURE_SWITCHES";
const INGRESS: &str = "CHRONO_ACTIVITY_INGRESS_AUDIT_ENABLED";
const INCREMENTAL_TEXT: &str = "CHRONO_AGENT_INCREMENTAL_TEXT_ENABLED";

#[test]
fn usage_cache_writes_are_default_off_and_require_a_boolean() {
    const KEY: &str = "CHRONO_AGENT_USAGE_CACHE_ENABLED";
    assert!(!configured(&[]).unwrap().features.agent_usage_cache);
    assert!(
        configured(&[(KEY, "true")])
            .unwrap()
            .features
            .agent_usage_cache
    );
    assert!(
        configured(&[(BUNDLE, &format!("{KEY}=true"))])
            .unwrap()
            .features
            .agent_usage_cache
    );
    assert_eq!(
        configured(&[(KEY, "yes")]).unwrap_err(),
        format!("{KEY} must be true or false")
    );
}
const IDLE_PACING: &str = "CHRONO_AGENT_RECONCILIATION_IDLE_PACING_ENABLED";
const SUBJECT: &str = "CHRONO_ACTIVITY_GATEWAY_AUDIT_SUBJECT";
const MACHINE: &str = "CHRONO_MANAGED_MACHINE_RUNTIME_UPDATES";

fn string_setting(key: &str, value: &str) -> String {
    format!("{key}={}", serde_json::to_string(value).unwrap())
}

#[test]
fn idle_reconciliation_pacing_is_independent_and_defaults_off() {
    assert!(
        !configured(&[])
            .unwrap()
            .features
            .pace_idle_agent_reconciliation
    );
    let bundle = format!("{IDLE_PACING}=true");
    let flags = configured(&[(BUNDLE, &bundle)]).unwrap().features;
    assert!(flags.pace_idle_agent_reconciliation);
    assert!(!flags.event_driven_reconciliation);
    assert!(
        !configured(&[(BUNDLE, &bundle), (IDLE_PACING, "false")])
            .unwrap()
            .features
            .pace_idle_agent_reconciliation
    );
    assert!(configured(&[(IDLE_PACING, "TRUE")]).is_err());
}

#[test]
fn incremental_text_uses_the_same_boolean_gate_from_either_source() {
    assert!(!configured(&[]).unwrap().features.incremental_text);

    for (value, expected, override_value) in [("true", true, "false"), ("false", false, "true")] {
        let bundle = format!("{INGRESS}=true,{INCREMENTAL_TEXT}={value}");
        let bundled = configured(&[(BUNDLE, &bundle)]).unwrap();
        let standalone = configured(&[(INGRESS, "true"), (INCREMENTAL_TEXT, value)]).unwrap();
        assert_eq!(bundled.features, standalone.features);
        assert_eq!(bundled.features.incremental_text, expected);

        let overridden =
            configured(&[(BUNDLE, &bundle), (INCREMENTAL_TEXT, override_value)]).unwrap();
        assert_eq!(overridden.features.incremental_text, !expected);
    }
}

#[test]
fn incremental_text_rejects_invalid_bundle_values_and_standalone_overrides() {
    for value in ["TRUE", "1", "\"true\""] {
        let bundle = format!("{INCREMENTAL_TEXT}={value}");
        assert_eq!(
            configured(&[(BUNDLE, &bundle)]).unwrap_err(),
            format!("{BUNDLE} entry 1 must set {INCREMENTAL_TEXT} to true or false")
        );
    }

    let bundle = format!("{INCREMENTAL_TEXT}=true");
    assert_eq!(
        configured(&[(BUNDLE, &bundle), (INCREMENTAL_TEXT, "")]).unwrap_err(),
        format!("{INCREMENTAL_TEXT} must be true or false")
    );
}

#[test]
fn startup_uses_the_same_settings_from_mixed_bundle_or_standalone() {
    let subject = "synthetic,gateway=actor\"é";
    let bundle = format!(
        "{INGRESS}=true, {}, {} ,CHRONO_V2_UI_TRANSPORT_ENABLED=false",
        string_setting(SUBJECT, subject),
        string_setting(MACHINE, "all")
    );
    let bundled = configured(&[(BUNDLE, &bundle)]).unwrap();
    let standalone = configured(&[
        (INGRESS, "true"),
        (SUBJECT, subject),
        (MACHINE, "all"),
        ("CHRONO_V2_UI_TRANSPORT_ENABLED", "false"),
    ])
    .unwrap();
    assert!(bundled.activity_ingress_audit_enabled);
    assert!(standalone.activity_ingress_audit_enabled);
    assert_eq!(
        bundled.activity_gateway_audit_subject,
        standalone.activity_gateway_audit_subject
    );
    assert_eq!(
        bundled.activity_gateway_audit_subject.unwrap().as_str(),
        subject
    );
    assert_eq!(bundled.features, standalone.features);
    assert_eq!(bundled.features.managed_machine_updates.mode(), "all");
    assert!(!bundled.features.v2_ui_transport);
}

#[test]
fn bundled_machine_modes_preserve_default_and_exact_canary_scope() {
    let default = configured(&[]).unwrap();
    assert!(!default.activity_ingress_audit_enabled);
    assert!(default.activity_gateway_audit_subject.is_none());
    assert_eq!(default.features.managed_machine_updates.mode(), "disabled");

    let disabled = string_setting(MACHINE, "disabled");
    let bundled = configured(&[(BUNDLE, &disabled)]).unwrap();
    assert_eq!(
        bundled.features.managed_machine_updates,
        default.features.managed_machine_updates
    );

    let allowed = SandboxId::generate();
    let canary = string_setting(MACHINE, allowed.as_str());
    let bundled = configured(&[(BUNDLE, &canary)])
        .unwrap()
        .features
        .managed_machine_updates;
    let standalone = configured(&[(MACHINE, allowed.as_str())])
        .unwrap()
        .features
        .managed_machine_updates;
    assert_eq!(bundled, standalone);
    assert!(bundled.includes(&allowed));
    assert!(!bundled.includes(&SandboxId::generate()));
}

#[test]
fn bundled_string_values_use_existing_validation_and_redacted_errors() {
    let oversized = "a".repeat(257);
    for (key, values) in [
        (
            SUBJECT,
            ["", " leading", "trailing ", "a\u{0008}b", &oversized],
        ),
        (
            MACHINE,
            [
                "",
                "true",
                "all ",
                "ALL",
                "sbx_0000000000000000000000000000000A",
            ],
        ),
    ] {
        for value in values {
            let bundle = string_setting(key, value);
            let error = configured(&[(BUNDLE, &bundle)]).unwrap_err();
            assert_eq!(error, configured(&[(key, value)]).unwrap_err());
            assert!(error.contains(key));
            assert!(!error.contains(&bundle));
        }
    }
}

#[test]
fn startup_rejects_wrong_types_unknown_keys_duplicates_and_unbounded_bundles() {
    for entry in [
        format!("{INGRESS}=TRUE"),
        string_setting(INGRESS, "true"),
        format!("{SUBJECT}=123"),
        format!("{MACHINE}=false"),
        format!("{MACHINE}=\"unterminated"),
        format!("{MACHINE}=\"all\"\"disabled\""),
        format!("{SUBJECT}=\"synthetic\","),
        "CHRONO_UNSUPPORTED=\"synthetic\"".to_owned(),
    ] {
        let error = configured(&[(BUNDLE, &entry)]).unwrap_err();
        assert!(error.starts_with("CHRONO_FEATURE_SWITCHES entry "));
        assert!(!error.contains(&entry));
    }
    for (key, entry) in [
        (INGRESS, format!("{INGRESS}=true")),
        (SUBJECT, string_setting(SUBJECT, "synthetic,gateway=actor")),
        (MACHINE, string_setting(MACHINE, "all")),
    ] {
        let bundle = format!("{entry},{entry}");
        assert_eq!(
            configured(&[(BUNDLE, &bundle)]).unwrap_err(),
            format!("{BUNDLE} entry 2 repeats {key}")
        );
    }
    assert_eq!(
        configured(&[(BUNDLE, &" ".repeat(16 * 1024 + 1))]).unwrap_err(),
        format!("{BUNDLE} exceeds 16384 bytes")
    );
}

#[test]
fn retired_image_manager_key_is_accepted_but_not_returned_by_bundle_lookup() {
    const RETIRED: &str = "CHRONO_IMAGE_MANAGER_RETIREMENT_ENABLED";
    for value in ["true", "false"] {
        let bundle = format!("{RETIRED}={value},{INCREMENTAL_TEXT}=true");
        let mut lookup = crate::config::feature_switches::with_bundle(
            |key| Ok((key == BUNDLE).then(|| bundle.clone())),
            [],
        )
        .unwrap();
        assert_eq!(lookup(RETIRED).unwrap(), None);
        assert_eq!(lookup(INCREMENTAL_TEXT).unwrap().as_deref(), Some("true"));
        assert!(
            configured(&[(BUNDLE, &bundle)])
                .unwrap()
                .features
                .incremental_text
        );
    }
}

#[test]
fn startup_prefers_standalone_settings_and_refuses_invalid_explicit_overrides() {
    let bundle = format!(
        "{INGRESS}=true,{},{}",
        string_setting(SUBJECT, "synthetic-bundled"),
        string_setting(MACHINE, "all")
    );
    let config = configured(&[
        (BUNDLE, &bundle),
        (INGRESS, "false"),
        (SUBJECT, "synthetic-standalone"),
        (MACHINE, "disabled"),
    ])
    .unwrap();
    assert!(!config.activity_ingress_audit_enabled);
    assert_eq!(
        config.activity_gateway_audit_subject.unwrap().as_str(),
        "synthetic-standalone"
    );
    assert_eq!(config.features.managed_machine_updates.mode(), "disabled");

    for key in [INGRESS, SUBJECT, MACHINE] {
        assert_eq!(
            configured(&[(BUNDLE, &bundle), (key, "")]).unwrap_err(),
            configured(&[(key, "")]).unwrap_err()
        );
    }
}

#[test]
fn native_home_readiness_recheck_uses_the_same_boolean_gate_from_either_source() {
    const SWITCH: &str = "CHRONO_SANDBOX_NATIVE_HOME_READINESS_RECHECK_ENABLED";
    assert!(
        !configured(&[])
            .unwrap()
            .features
            .native_home_readiness_recheck_enabled
    );
    for (value, expected, override_value) in [("true", true, "false"), ("false", false, "true")] {
        let bundle = format!("{INGRESS}=true,{SWITCH}={value}");
        let bundled = configured(&[(BUNDLE, &bundle)]).unwrap();
        let standalone = configured(&[(INGRESS, "true"), (SWITCH, value)]).unwrap();
        assert_eq!(bundled.features, standalone.features);
        assert_eq!(
            bundled.features.native_home_readiness_recheck_enabled,
            expected
        );

        let overridden = configured(&[(BUNDLE, &bundle), (SWITCH, override_value)]).unwrap();
        assert_eq!(
            overridden.features.native_home_readiness_recheck_enabled,
            !expected
        );
    }
}

#[test]
fn native_prepared_guidance_alignment_uses_the_same_boolean_gate_from_either_source() {
    const SWITCH: &str = "CHRONO_NATIVE_PREPARED_GUIDANCE_ALIGNMENT_ENABLED";
    assert!(
        !configured(&[])
            .unwrap()
            .features
            .native_prepared_guidance_alignment_enabled
    );
    for (value, expected, override_value) in [("true", true, "false"), ("false", false, "true")] {
        let bundle = format!("{INGRESS}=true,{SWITCH}={value}");
        let bundled = configured(&[(BUNDLE, &bundle)]).unwrap();
        let standalone = configured(&[(INGRESS, "true"), (SWITCH, value)]).unwrap();
        assert_eq!(bundled.features, standalone.features);
        assert_eq!(
            bundled.features.native_prepared_guidance_alignment_enabled,
            expected
        );

        let overridden = configured(&[(BUNDLE, &bundle), (SWITCH, override_value)]).unwrap();
        assert_eq!(
            overridden
                .features
                .native_prepared_guidance_alignment_enabled,
            !expected
        );
    }
}

#[test]
fn native_install_fallback_uses_the_same_boolean_gate_from_either_source() {
    const SWITCH: &str = "CHRONO_SANDBOX_NATIVE_INSTALL_FALLBACK_ENABLED";
    assert!(
        !configured(&[])
            .unwrap()
            .features
            .native_install_fallback_enabled
    );
    for (value, expected, override_value) in [("true", true, "false"), ("false", false, "true")] {
        let bundle = format!("{SWITCH}={value}");
        let bundled = configured(&[(BUNDLE, &bundle)]).unwrap();
        let standalone = configured(&[(SWITCH, value)]).unwrap();
        assert_eq!(bundled.features, standalone.features);
        assert_eq!(bundled.features.native_install_fallback_enabled, expected);

        let overridden = configured(&[(BUNDLE, &bundle), (SWITCH, override_value)]).unwrap();
        assert_eq!(
            overridden.features.native_install_fallback_enabled,
            !expected
        );
    }
    assert!(configured(&[(BUNDLE, &format!("{SWITCH}=TRUE"))]).is_err());
    assert!(configured(&[(SWITCH, "TRUE")]).is_err());
}

#[test]
fn resource_list_batch_reads_uses_the_same_boolean_gate_from_either_source() {
    const SWITCH: &str = "CHRONO_RESOURCE_LIST_BATCH_READS_ENABLED";
    assert!(!configured(&[]).unwrap().features.resource_list_batch_reads);

    for (value, expected, override_value) in [("true", true, "false"), ("false", false, "true")] {
        let bundle = format!("{INGRESS}=true,{SWITCH}={value}");
        let bundled = configured(&[(BUNDLE, &bundle)]).unwrap();
        let standalone = configured(&[(INGRESS, "true"), (SWITCH, value)]).unwrap();
        assert_eq!(bundled.features, standalone.features);
        assert_eq!(bundled.features.resource_list_batch_reads, expected);

        let single_bundle = format!("{SWITCH}={value}");
        let single_bundled = configured(&[(BUNDLE, &single_bundle)]).unwrap();
        let single_standalone = configured(&[(SWITCH, value)]).unwrap();
        assert_eq!(single_bundled.features, single_standalone.features);
        assert_eq!(single_bundled.features.resource_list_batch_reads, expected);

        let overridden = configured(&[(BUNDLE, &bundle), (SWITCH, override_value)]).unwrap();
        assert_eq!(overridden.features.resource_list_batch_reads, !expected);
    }

    for invalid in ["", "TRUE", "1", "\"true\""] {
        let bundle = format!("{SWITCH}={invalid}");
        assert_eq!(
            configured(&[(BUNDLE, &bundle)]).unwrap_err(),
            format!("{BUNDLE} entry 1 must set {SWITCH} to true or false")
        );
    }

    let valid_bundle = format!("{SWITCH}=true");
    for invalid in ["", "TRUE", "1", " true "] {
        assert_eq!(
            configured(&[(BUNDLE, &valid_bundle), (SWITCH, invalid)]).unwrap_err(),
            format!("{SWITCH} must be true or false")
        );
    }
}

const PART_ONE: &str = "CHRONO_FEATURE_SWITCHES_1";
const PART_TWO: &str = "CHRONO_FEATURE_SWITCHES_2";
const PART_TEN: &str = "CHRONO_FEATURE_SWITCHES_10";

#[test]
fn numbered_parts_merge_alongside_the_original_bundle() {
    let first = format!("{IDLE_PACING}=true");
    let subject = "synthetic,actor=\"quoted\"";
    let tenth = string_setting(SUBJECT, subject);
    let config = configured(&[
        (PART_TEN, &tenth),
        (PART_TWO, ""),
        (PART_ONE, &first),
        (BUNDLE, "CHRONO_V2_UI_TRANSPORT_ENABLED=true"),
        ("CHRONO_V2_UI_TRANSPORT_ENABLED", "false"),
    ])
    .unwrap();

    assert!(config.features.pace_idle_agent_reconciliation);
    assert!(!config.features.v2_ui_transport);
    assert_eq!(
        config.activity_gateway_audit_subject.unwrap().as_str(),
        subject
    );
}

#[test]
fn numbered_parts_report_both_sources_in_numeric_order() {
    let original = format!("{IDLE_PACING}=true");
    for value in ["true", "false"] {
        let other = format!("{IDLE_PACING}={value}");
        let error = configured(&[(PART_TEN, &other), (PART_TWO, &original)]).unwrap_err();
        assert_eq!(
            error,
            format!("{IDLE_PACING} appears in both {PART_TWO} and {PART_TEN}")
        );

        let error = configured(&[(PART_TWO, &other), (BUNDLE, &original)]).unwrap_err();
        assert_eq!(
            error,
            format!("{IDLE_PACING} appears in both {BUNDLE} and {PART_TWO}")
        );
    }
}

#[test]
fn numbered_parts_reject_any_standalone_value_for_the_same_switch() {
    let bundled = format!("{IDLE_PACING}=true");
    for value in ["true", "false", "", "invalid"] {
        let error = configured(&[(PART_ONE, &bundled), (IDLE_PACING, value)]).unwrap_err();
        assert_eq!(
            error,
            format!(
                "{IDLE_PACING} appears in both {PART_ONE} and standalone variable {IDLE_PACING}"
            )
        );
    }
}

#[test]
fn numbered_parts_enforce_the_maximum_in_utf8_bytes() {
    let entry = format!("{IDLE_PACING}=true");
    let remaining = 4096 - entry.len();
    let at_limit = format!(
        "{entry}{}{}",
        " ".repeat(remaining % 3),
        "\u{2003}".repeat(remaining / 3)
    );
    assert_eq!(at_limit.len(), 4096);
    assert!(
        configured(&[(PART_ONE, &at_limit)])
            .unwrap()
            .features
            .pace_idle_agent_reconciliation
    );
    let oversized = format!("{at_limit} ");
    assert_eq!(
        configured(&[(PART_TWO, &oversized)]).unwrap_err(),
        format!("{PART_TWO} exceeds 4096 bytes")
    );
}

#[test]
fn numbered_parts_require_canonical_numbers() {
    for name in [
        "CHRONO_FEATURE_SWITCHES_",
        "CHRONO_FEATURE_SWITCHES_0",
        "CHRONO_FEATURE_SWITCHES_01",
        "CHRONO_FEATURE_SWITCHES_first",
    ] {
        assert_eq!(
            configured(&[(name, "")]).unwrap_err(),
            "CHRONO_FEATURE_SWITCHES_ requires a positive integer suffix without leading zeros"
        );
    }
}
