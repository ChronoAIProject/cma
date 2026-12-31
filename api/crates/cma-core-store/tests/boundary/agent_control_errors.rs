//! Every refusal of a store, as the caller of an Agent control gets it.
use super::store_errors::every_store_error;
use cma_core_store::agent_control_errors::{store_error, unavailable, unknown_control};
use layer2_core::sandbox::store::AgentControlStoreError;

#[test]
fn every_store_error_has_its_control_error() {
    for (name, error) in every_store_error() {
        let text = error.to_string();
        let expected = match name {
            "NotFound" => AgentControlStoreError::NotFound,
            "Corrupt" => AgentControlStoreError::Corrupt("private detail".into()),
            _ => AgentControlStoreError::Unavailable(text),
        };
        assert_eq!(store_error(error), expected, "{name}");
    }
}

#[test]
fn a_driver_error_and_an_unknown_commit_keep_their_text() {
    let error = mongodb::error::Error::custom("no answer");
    let text = error.to_string();
    assert!(text.contains("no answer"));
    assert_eq!(
        unavailable(error),
        AgentControlStoreError::Unavailable(text)
    );
    assert_eq!(
        unknown_control("no reply"),
        AgentControlStoreError::Unavailable(
            "agent control commit remained unknown: no reply".into()
        )
    );
}
