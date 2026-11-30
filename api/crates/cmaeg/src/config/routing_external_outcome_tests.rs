use super::{super::graduated::flag, RoutingConfig};
use std::env::VarError;

#[test]
fn external_outcome_observation_is_opt_in() {
    let key = "CMAEG_EXTERNAL_OUTCOME_OBSERVATION_ENABLED";
    assert!(!flag(key, &mut |_| Err(VarError::NotPresent)).unwrap());
    assert!(flag(key, &mut |_| Ok("true".into())).unwrap());
    let config = RoutingConfig {
        external_outcome_observation_enabled: true,
        ..Default::default()
    };
    assert!(config.validate().is_err());
}
