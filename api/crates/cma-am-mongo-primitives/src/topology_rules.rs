#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("topology_rules_spec.rs");

/// Rule — Preserve the Agent Manager standalone refusal supplied to Kit Mongo.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures standalone_diagnostic_rule(result)))]
pub fn standalone_diagnostic() -> &'static str {
    "sandbox-model transactions require a replica set or mongos"
}
