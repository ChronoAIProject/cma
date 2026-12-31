//! Wire metadata for the existing Agent artifact download response.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_artifact_rules_spec.rs");

/// Retain the complete metadata identifier in the download header.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_disposition_rule(identifier, &result)))]
pub fn artifact_disposition(identifier: &str) -> String {
    let mut value = String::new();
    value.push_str("attachment; filename=\"artifact-");
    value.push_str(identifier);
    value.push_str(".bin\"");
    value
}
