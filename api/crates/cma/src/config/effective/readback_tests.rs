use super::tests::{decode, setting};
use super::*;

#[test]
fn parsed_gate_is_observed_in_both_service_modes() {
    const KEY: &str = "CHRONO_EFFECTIVE_CONFIG_READBACK_ENABLED";
    for backend_free in [false, true] {
        for value in [None, Some("false"), Some("true"), Some("TRUE"), Some("")] {
            let mut overrides = Vec::new();
            if backend_free {
                overrides.extend([
                    ("CHRONO_SANDBOX_PROVIDER", "none"),
                    ("CHRONO_ENVIRONMENT", "development"),
                ]);
            }
            if let Some(value) = value {
                overrides.push((KEY, value));
            }
            let parsed = crate::config::test_fixture::with_lookup(&overrides, None, |read| {
                parse_from(
                    RegisteredLookup::new(|name: &str| {
                        read(name).unwrap().ok_or(VarError::NotPresent)
                    }),
                    Origin::Default,
                )
            });
            if matches!(value, Some("TRUE" | "")) {
                assert_eq!(
                    parsed.err().unwrap(),
                    format!("{KEY} must be true or false")
                );
                continue;
            }
            let (config, recorder) = parsed.unwrap();
            let enabled = match config {
                StartupConfig::Execution(config) => config.effective_config_readback,
                StartupConfig::BackendFree(config) => config.effective_config_readback,
            };
            assert_eq!(enabled, value == Some("true"));
            let snapshot = decode(recorder);
            let row = setting(&snapshot, KEY);
            assert_eq!(row["value"], enabled);
            assert_eq!(
                row["source"],
                if value.is_some() { "env" } else { "default" }
            );
        }
    }
}
