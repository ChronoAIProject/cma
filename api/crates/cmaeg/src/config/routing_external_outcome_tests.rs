use super::super::graduated::flag;
use std::env::VarError;

#[test]
fn external_outcome_observation_is_opt_in() {
    let key = "CMAEG_EXTERNAL_OUTCOME_OBSERVATION_ENABLED";
    assert!(!flag(key, &mut |_| Err(VarError::NotPresent)).unwrap());
    assert!(flag(key, &mut |_| Ok("true".into())).unwrap());
}

#[test]
fn preparation_acknowledgement_is_opt_in() {
    let key = "CMAEG_ROUTED_PREPARATION_ACKNOWLEDGEMENT_ENABLED";
    assert!(!flag(key, &mut |_| Err(VarError::NotPresent)).unwrap());
    assert!(flag(key, &mut |_| Ok("true".into())).unwrap());
}
