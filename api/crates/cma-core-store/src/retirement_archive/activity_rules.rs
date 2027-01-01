//! Query the recorded resource activities, refusing ambiguous encoded paths.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("activity_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActivityProbe {
    pub collection: &'static str,
    pub kind_field: &'static str,
    pub kind: &'static str,
    pub target_field: &'static str,
    pub encoded_path: &'static str,
    pub timeout_seconds: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActivitySelection<'a, T> {
    pub resources: &'a [T],
    pub sandboxes: &'a [T],
    pub sandbox_prefix: &'static str,
    pub api_path: &'static str,
    pub target_expression: &'static str,
    pub empty_target: &'static str,
    pub segment_separator: &'static str,
    pub matches_greater_than: i32,
}

#[cfg_attr(verus_keep_ghost, verus_spec(probe => ensures archive_activity_probe_rule(probe)))]
pub fn activity_probe() -> ActivityProbe {
    ActivityProbe {
        collection: "activity",
        kind_field: "record.target.kind",
        kind: "resource",
        target_field: "record.target.id",
        encoded_path: "^/.*%",
        timeout_seconds: 30,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures archive_activity_selection_rule(encoded_path_found, resources, sandboxes, result)
))]
pub fn activity_selection<'a, T>(
    encoded_path_found: bool,
    resources: &'a [T],
    sandboxes: &'a [T],
) -> Option<ActivitySelection<'a, T>> {
    if encoded_path_found {
        return None;
    }
    Some(ActivitySelection {
        resources,
        sandboxes,
        sandbox_prefix: "sandbox:",
        api_path: "^/api/v1/",
        target_expression: "$record.target.id",
        empty_target: "",
        segment_separator: "/",
        matches_greater_than: 0,
    })
}
