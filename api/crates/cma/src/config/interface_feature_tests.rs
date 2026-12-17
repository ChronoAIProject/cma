use super::test_fixture::configured;

#[test]
fn interface_feature_flags_are_strict_independent_booleans() {
    let config = configured(&[]).expect("existing configuration starts");
    assert!(!config.features.retained_reopen_enabled);
    assert!(!config.features.model_budget_writes_enabled);
    assert!(!config.features.model_request_budget_writes_enabled);
    assert!(!config.features.platform_spend_writes_enabled);
    assert!(!config.features.platform_counter_shards);
    // Graduated: unset enables the V2 transport.
    assert!(config.features.v2_ui_transport);
    assert!(!config.features.trigger_command_admission);
    assert!(!config.features.github_repository_preflight);
    assert!(!config.features.nyxid_resource_request);
    assert!(!config.features.document_revocation_reserve);
    assert!(!config.features.retained_context_lookup);
    assert!(!config.features.control_receipt_lookup);
    assert!(!config.features.read_only_input_receipts);
    assert!(!config.features.event_driven_reconciliation);
    for key in [
        "CHRONO_RETAINED_REOPEN_ENABLED",
        "CHRONO_MODEL_BUDGET_WRITES_ENABLED",
        "CHRONO_MODEL_REQUEST_BUDGET_WRITES_ENABLED",
        "CHRONO_PLATFORM_SPEND_WRITES_ENABLED",
        "CHRONO_PLATFORM_COUNTER_SHARDS_ENABLED",
        "CHRONO_V2_UI_TRANSPORT_ENABLED",
        "CHRONO_TRIGGER_COMMAND_ADMISSION_ENABLED",
        "CHRONO_GITHUB_REPOSITORY_PREFLIGHT_ENABLED",
        "CHRONO_NYXID_RESOURCE_REQUEST_ENABLED",
        "CHRONO_DOCUMENT_REVOCATION_RESERVE_ENABLED",
        "CHRONO_CMAEG_RETAINED_CONTEXT_LOOKUP_ENABLED",
        "CHRONO_RESPONSE_CONTROL_RECEIPT_LOOKUP_ENABLED",
        "CHRONO_RESPONSE_INPUT_RECEIPT_READ_ONLY_ENABLED",
        "CHRONO_AGENT_RECONCILIATION_EVENT_DRIVEN_ENABLED",
    ] {
        let config = configured(&[(key, "true")]).unwrap();
        assert_eq!(
            config.features.retained_reopen_enabled,
            key == "CHRONO_RETAINED_REOPEN_ENABLED"
        );
        assert!(
            !configured(&[(key, "false")])
                .unwrap()
                .features
                .retained_reopen_enabled
        );
        assert_eq!(
            config.features.model_budget_writes_enabled,
            key == "CHRONO_MODEL_BUDGET_WRITES_ENABLED"
        );
        assert_eq!(
            config.features.model_request_budget_writes_enabled,
            key == "CHRONO_MODEL_REQUEST_BUDGET_WRITES_ENABLED"
        );
        assert_eq!(
            config.features.platform_counter_shards,
            key == "CHRONO_PLATFORM_COUNTER_SHARDS_ENABLED"
        );
        assert_eq!(
            config.features.platform_spend_writes_enabled,
            key == "CHRONO_PLATFORM_SPEND_WRITES_ENABLED"
        );
        assert!(
            !configured(&[(key, "false")])
                .unwrap()
                .features
                .platform_spend_writes_enabled
        );
        assert!(
            !configured(&[(key, "false")])
                .unwrap()
                .features
                .model_request_budget_writes_enabled
        );
        assert!(
            !configured(&[(key, "false")])
                .unwrap()
                .features
                .model_budget_writes_enabled
        );
        assert!(config.features.v2_ui_transport);
        assert_eq!(
            configured(&[(key, "false")])
                .unwrap()
                .features
                .v2_ui_transport,
            key != "CHRONO_V2_UI_TRANSPORT_ENABLED"
        );
        assert_eq!(
            config.features.trigger_command_admission,
            key == "CHRONO_TRIGGER_COMMAND_ADMISSION_ENABLED"
        );
        assert_eq!(
            config.features.github_repository_preflight,
            key == "CHRONO_GITHUB_REPOSITORY_PREFLIGHT_ENABLED"
        );
        assert_eq!(
            config.features.nyxid_resource_request,
            key == "CHRONO_NYXID_RESOURCE_REQUEST_ENABLED"
        );
        assert_eq!(
            config.features.document_revocation_reserve,
            key == "CHRONO_DOCUMENT_REVOCATION_RESERVE_ENABLED"
        );
        assert_eq!(
            config.features.retained_context_lookup,
            key == "CHRONO_CMAEG_RETAINED_CONTEXT_LOOKUP_ENABLED"
        );
        assert_eq!(
            config.features.control_receipt_lookup,
            key == "CHRONO_RESPONSE_CONTROL_RECEIPT_LOOKUP_ENABLED"
        );
        assert_eq!(
            config.features.read_only_input_receipts,
            key == "CHRONO_RESPONSE_INPUT_RECEIPT_READ_ONLY_ENABLED"
        );
        assert_eq!(
            config.features.event_driven_reconciliation,
            key == "CHRONO_AGENT_RECONCILIATION_EVENT_DRIVEN_ENABLED"
        );
        assert!(
            !configured(&[(key, "false")])
                .unwrap()
                .features
                .document_revocation_reserve
        );
        assert_eq!(
            configured(&[(key, "enabled")]).unwrap_err(),
            format!("{key} must be true or false")
        );
    }
}

#[test]
fn retired_onboarding_flag_remains_startup_compatible() {
    let key = "CHRONO_ONBOARDING_COMMAND_ADMISSION_ENABLED";
    configured(&[]).expect("retired flag can be absent");
    for value in ["true", "false"] {
        configured(&[(key, value)]).expect("retired flag can keep its configured value");
    }
    assert_eq!(
        configured(&[(key, "enabled")]).unwrap_err(),
        format!("{key} must be true or false")
    );
}

#[test]
fn terminal_observation_is_strict_and_default_off() {
    let key = "CHRONO_TERMINAL_OBSERVATION_ENABLED";
    assert!(!configured(&[]).unwrap().terminal_observation);
    assert!(!configured(&[(key, "false")]).unwrap().terminal_observation);
    assert!(configured(&[(key, "true")]).unwrap().terminal_observation);
    assert!(configured(&[(key, "enabled")]).is_err());
}
