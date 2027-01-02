//! The published release takes precedence over deployment bootstrap pins for new work.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("released_snapshot_spec.rs");

/// The full published snapshot or the original two deployment pins at bootstrap.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReleasedRuntimeChoice<'a, T> {
    Published(T),
    Bootstrap {
        agent: &'a str,
        machine: Option<&'a str>,
    },
}

/// Rule — Keep a published snapshot whole. At bootstrap, use the configured pins and an empty missing Agent pin.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures released_snapshot_rule(published, bootstrap_agent, bootstrap_machine, result),
))]
pub fn select_released_snapshot<'a, T>(
    published: Option<T>,
    bootstrap_agent: Option<&'a str>,
    bootstrap_machine: Option<&'a str>,
) -> ReleasedRuntimeChoice<'a, T> {
    match published {
        Some(snapshot) => ReleasedRuntimeChoice::Published(snapshot),
        None => ReleasedRuntimeChoice::Bootstrap {
            agent: bootstrap_agent.unwrap_or(""),
            machine: bootstrap_machine,
        },
    }
}

/// Rule — Use the published Agent image when present. Otherwise keep the optional bootstrap pin.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures managed_agent_release_rule(published_agent, bootstrap_agent, result),
))]
pub fn select_managed_agent_release(
    published_agent: Option<String>,
    bootstrap_agent: Option<&str>,
) -> Option<String> {
    match (published_agent, bootstrap_agent) {
        (Some(agent), _) => Some(agent),
        (None, Some(agent)) => Some(agent.to_owned()),
        (None, None) => None,
    }
}
