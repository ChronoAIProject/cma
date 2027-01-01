//! Every refusal of a store, as the caller of an Agent control gets it.
use super::{
    control_parents::every_control_error,
    store_errors::{driver_error, every_store_error},
};
use cma_core_store::agent_control_errors::{
    history_error, stop_error, store_error, unavailable, unknown_control,
};
use layer2_core::sandbox::store::{AgentControlStoreError, SandboxStoreError};

#[test]
fn every_store_error_has_its_control_error() {
    for (name, error) in every_store_error() {
        let text = error.to_string();
        let expected = match name {
            "NotFound" => AgentControlStoreError::NotFound,
            "Corrupt" => AgentControlStoreError::Corrupt("detail".into()),
            _ => AgentControlStoreError::Unavailable(text),
        };
        assert_eq!(store_error(error), expected, "{name}");
    }
}

#[test]
fn a_refused_stop_keeps_its_conflict() {
    for ((name, error), (_, same)) in every_store_error().into_iter().zip(every_store_error()) {
        let expected = match name {
            "Conflict" => AgentControlStoreError::Conflict,
            _ => store_error(same),
        };
        assert_eq!(stop_error(error), expected, "{name}");
    }
}

#[test]
fn a_driver_error_and_an_unknown_commit_keep_their_text() {
    let error = driver_error("no answer");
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

/// The table of the control errors names every variant once.
#[test]
fn every_control_error_has_its_store_error() {
    for error in every_control_error() {
        let name = format!("{error:?}");
        let expected = match &error {
            AgentControlStoreError::NotFound => SandboxStoreError::NotFound,
            AgentControlStoreError::Corrupt(_) => SandboxStoreError::Corrupt("receipt".into()),
            AgentControlStoreError::Unavailable(_) => {
                SandboxStoreError::Unavailable("database".into())
            }
            AgentControlStoreError::CreditRestricted => SandboxStoreError::CreditRestricted,
            _ => SandboxStoreError::Conflict,
        };
        assert_eq!(history_error(error), expected, "{name}");
    }
}
