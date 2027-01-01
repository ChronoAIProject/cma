//! Exact deployment release identity and image selection.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("released_runtime_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReleaseIdentity<'a> {
    pub revision: u64,
    pub agent: &'a str,
    pub machine: Option<&'a str>,
    pub lanes: Option<(u64, Option<u64>)>,
}

// Rule — Recognize only the configured agent image or the exact present machine image.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures released_image_allowed_rule(agent, machine, uri, result)))]
pub fn released_image_allowed(agent: &str, machine: Option<&str>, uri: &str) -> bool {
    agent == uri || matches!(machine, Some(image) if image == uri)
}

// Rule — A pinned snapshot matches its complete image and revision identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures released_snapshot_matches_rule(pinned, requested, result)))]
pub fn released_snapshot_matches(
    pinned: ReleaseIdentity<'_>,
    requested: ReleaseIdentity<'_>,
) -> bool {
    pinned.revision == requested.revision
        && pinned.agent == requested.agent
        && match (pinned.machine, requested.machine) {
            (None, None) => true,
            (Some(pinned), Some(requested)) => pinned == requested,
            _ => false,
        }
        && pinned.lanes == requested.lanes
}
