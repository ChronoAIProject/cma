use cma_agent_manager::config::startup_schema::{StartupSchemaMode, KEY};

use crate::config::test_fixture::configured;

const FLEET: &str = "CHRONO_AGENT_LOG_FLEET_PERCENT";

#[test]
fn startup_keeps_fleet_off_and_preserves_the_explicit_cohort() {
    let defaults = configured(&[]).unwrap();
    assert_eq!(defaults.agent_log_fleet_percent, 0);
    assert!(defaults.bounded_admission_agents.is_empty());

    for value in ["0", "100", "invalid"] {
        let fleet_only = configured(&[(FLEET, value)]).unwrap();
        assert_eq!(fleet_only.agent_log_fleet_percent, 0);
        assert!(fleet_only.bounded_admission_agents.is_empty());

        let explicit = configured(&[
            (FLEET, value),
            ("CHRONO_AGENT_LOG_ADMISSION_AGENTS", "agt_one"),
        ])
        .unwrap();
        assert_eq!(explicit.agent_log_fleet_percent, 0);
        assert_eq!(
            explicit.bounded_admission_agents,
            [layer2_core::AgentId("agt_one".into())]
        );
    }
}

#[test]
fn fleet_percentage_remains_unsupported_in_feature_bundles() {
    for source in ["CHRONO_FEATURE_SWITCHES", "CHRONO_FEATURE_SWITCHES_1"] {
        let result = configured(&[(source, &format!("{FLEET}=100"))]);
        assert_eq!(
            result.unwrap_err(),
            format!("{source} entry 1 has an unsupported switch")
        );
    }
}

#[test]
fn process_configuration_preserves_the_parsed_startup_mode() {
    let key_path = std::env::temp_dir().join(format!("cma-schema-config-{}", uuid::Uuid::new_v4()));
    std::fs::write(&key_path, "fixture-only").unwrap();
    for value in [None, Some("false"), Some("true"), Some("untrusted-input")] {
        let result = crate::config::Config::from_lookup(|key| {
            let value = match key {
                KEY => value.map(str::to_owned),
                "CHRONO_AUTH_MODE" => Some("trusted".into()),
                "CHRONO_MONGODB_URI" => Some("mongodb://localhost/fixture".into()),
                "CHRONO_AUTH_ENCRYPTION_KEY" => {
                    Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into())
                }
                "CHRONO_SANDBOX_BASE_URL" => Some("http://sandbox.example".into()),
                "CHRONO_SANDBOX_API_KEY_FILE" => Some(key_path.to_str().unwrap().into()),
                "CHRONO_SANDBOX_IMAGE" => Some(format!(
                    "registry.example/cma-runtime:v1@sha256:{}",
                    "a".repeat(64)
                )),
                "CHRONO_SANDBOX_NAMESPACE" => Some("fixture".into()),
                "CHRONO_UPSTREAM_BASE_URL" => {
                    Some("https://models.example/api/v1/proxy/s/model".into())
                }
                "CHRONO_UPSTREAM_WIRE_API" => Some("responses".into()),
                "CHRONO_PLATFORM_BASE_URL" => Some("https://platform.example".into()),
                "CHRONO_DEPLOYMENT_ID" => Some("fixture".into()),
                _ => None,
            };
            Ok(value)
        });
        if value == Some("untrusted-input") {
            assert_eq!(result.unwrap_err(), format!("{KEY} must be true or false"));
        } else {
            let expected = if value == Some("true") {
                StartupSchemaMode::Enforce
            } else {
                StartupSchemaMode::Observe
            };
            assert_eq!(result.unwrap().startup_schema_mode, expected);
        }
    }
    std::fs::remove_file(key_path).unwrap();
}
