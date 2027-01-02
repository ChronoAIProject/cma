//! Equality of the complete retained preparation before custody proceeds.

pub(super) mod equality;
pub mod fields;

use crate::profiles::{AgentProfileSnapshot, WorkspaceProfileSnapshot};

use super::{observe_prepared_home, same_prepared_home_views, PreparedHome, Sandbox, WarmSandbox};
use equality::same_fields;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_lineage_spec.rs");

/// Borrow the original stored prepared reservation and owned inputs.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedLineageRef<'a> {
    pub reserved: &'a WarmSandbox,
    pub ownership_operation: &'a str,
    pub workspace_profile: &'a WorkspaceProfileSnapshot,
    pub agent_profile: &'a AgentProfileSnapshot,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReservationObservation<'a> {
    pub record: &'a WarmSandbox,
    pub home: Option<PreparedHome<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LineageObservation<'a> {
    pub lineage: PreparedLineageRef<'a>,
    pub home: Option<PreparedHome<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ParentObservation<'a> {
    pub owner: &'a str,
    pub origin: &'a super::SandboxOrigin,
    pub profile: &'a crate::profiles::SandboxProfileSnapshot,
    pub revision: u64,
    pub runtime: &'a Option<super::RuntimeBinding>,
    pub home: Option<PreparedHome<'a>>,
}

// formal: no decision — Keep the record and borrow the original reservation Home through the provider observation.
fn observe_reservation(record: &WarmSandbox) -> ReservationObservation<'_> {
    ReservationObservation {
        record,
        home: observe_prepared_home(record.home.as_deref()),
    }
}

// formal: no decision — Bind the observation to the retained reservation itself.
fn observe_lineage<'a>(lineage: PreparedLineageRef<'a>) -> LineageObservation<'a> {
    LineageObservation {
        home: observe_prepared_home(lineage.reserved.home.as_deref()),
        lineage,
    }
}

// formal: no decision — Bind the observation to the original parent lifecycle.
fn observe_parent(parent: &Sandbox) -> ParentObservation<'_> {
    ParentObservation {
        owner: parent.owner.0.as_str(),
        origin: &parent.origin,
        profile: &parent.profile,
        revision: parent.revision,
        runtime: &parent.runtime,
        home: observe_prepared_home(parent.lifecycle.home.as_deref()),
    }
}

/// Compare every ordered reservation field and both original optional Homes.
// formal: core — Compare both stored reservations using their own observed Homes. | sandbox::prepared_lineage::compare_reservations
pub fn same_prepared_reservation(left: &WarmSandbox, right: &WarmSandbox) -> bool {
    compare_reservations(&observe_reservation(left), &observe_reservation(right))
}

/// Require a held reservation and both exact owned profile snapshots.
// formal: core — Use the exact retained records and their own observed Homes. | sandbox::prepared_lineage::compare_lineage
pub fn prepared_lineage_matches(
    expected: PreparedLineageRef<'_>,
    held: Option<PreparedLineageRef<'_>>,
) -> bool {
    compare_lineage(observe_lineage(expected), held.map(observe_lineage))
}

/// Bind the retained preparation and the actual forward parent custody.
// formal: core — Preserve both observed parents and the original optional held lineage. | sandbox::prepared_lineage::compare_forward_lineage
pub fn prepared_forward_lineage_matches(
    expected_parent: &Sandbox,
    current_parent: &Sandbox,
    expected: PreparedLineageRef<'_>,
    held: Option<PreparedLineageRef<'_>>,
) -> bool {
    compare_forward_lineage(
        &observe_parent(expected_parent),
        &observe_parent(current_parent),
        observe_lineage(expected),
        held.map(observe_lineage),
    )
}

/// Compare the original rollback revision, complete runtime, Home and held lineage.
// formal: core — Preserve both observed parents and both required lineages. | sandbox::prepared_lineage::compare_rollback_lineage
pub fn prepared_rollback_lineage_matches(
    expected_parent: &Sandbox,
    current_parent: &Sandbox,
    expected: PreparedLineageRef<'_>,
    held: PreparedLineageRef<'_>,
) -> bool {
    compare_rollback_lineage(
        &observe_parent(expected_parent),
        &observe_parent(current_parent),
        observe_lineage(expected),
        observe_lineage(held),
    )
}

// Rule — Compare every ordered reservation field and both observed Homes.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures prepared_reservation_rule(left, right, equal)))]
pub fn compare_reservations(
    left: &ReservationObservation<'_>,
    right: &ReservationObservation<'_>,
) -> bool {
    let mut expected = Vec::new();
    let mut held = Vec::new();
    fields::reservation(&mut expected, left.record);
    fields::reservation(&mut held, right.record);
    same_fields(&expected, &held)
        && same_prepared_home_views(left.home.as_ref(), right.home.as_ref())
}

// Rule — Require a held reservation and both exact owned profile snapshots.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures prepared_lineage_rule(expected, held, equal)))]
pub fn compare_lineage(
    expected: LineageObservation<'_>,
    held: Option<LineageObservation<'_>>,
) -> bool {
    let Some(held) = held else {
        return false;
    };
    if !compare_reservations(
        &ReservationObservation {
            record: expected.lineage.reserved,
            home: expected.home,
        },
        &ReservationObservation {
            record: held.lineage.reserved,
            home: held.home,
        },
    ) || expected.lineage.ownership_operation != held.lineage.ownership_operation
    {
        return false;
    }
    let mut left = Vec::new();
    let mut right = Vec::new();
    fields::workspace(&mut left, expected.lineage.workspace_profile);
    fields::workspace(&mut right, held.lineage.workspace_profile);
    if !same_fields(&left, &right) {
        return false;
    }
    let mut left = Vec::new();
    let mut right = Vec::new();
    fields::agent(&mut left, expected.lineage.agent_profile);
    fields::agent(&mut right, held.lineage.agent_profile);
    same_fields(&left, &right)
}

// Rule — Require exact retained lineage and forward parent owner, origin, profile and Home.
#[cfg_attr(verus_keep_ghost, verus_spec(equal =>
    ensures prepared_forward_lineage_rule(expected_parent, current_parent, expected, held, equal),
))]
pub fn compare_forward_lineage(
    expected_parent: &ParentObservation<'_>,
    current_parent: &ParentObservation<'_>,
    expected: LineageObservation<'_>,
    held: Option<LineageObservation<'_>>,
) -> bool {
    if !compare_lineage(expected, held) || expected_parent.owner != current_parent.owner {
        return false;
    }
    let mut left = Vec::new();
    let mut right = Vec::new();
    fields::origin(&mut left, expected_parent.origin);
    fields::origin(&mut right, current_parent.origin);
    if !same_fields(&left, &right) {
        return false;
    }
    let mut left = Vec::new();
    let mut right = Vec::new();
    fields::sandbox(&mut left, expected_parent.profile);
    fields::sandbox(&mut right, current_parent.profile);
    same_fields(&left, &right)
        && same_prepared_home_views(expected_parent.home.as_ref(), current_parent.home.as_ref())
}

// Rule — Require the original rollback revision, complete runtime, Home and held lineage.
#[cfg_attr(verus_keep_ghost, verus_spec(equal =>
    ensures prepared_rollback_lineage_rule(expected_parent, current_parent, expected, held, equal),
))]
pub fn compare_rollback_lineage(
    expected_parent: &ParentObservation<'_>,
    current_parent: &ParentObservation<'_>,
    expected: LineageObservation<'_>,
    held: LineageObservation<'_>,
) -> bool {
    if expected_parent.revision != current_parent.revision {
        return false;
    }
    let mut left = Vec::new();
    let mut right = Vec::new();
    fields::runtime(&mut left, expected_parent.runtime);
    fields::runtime(&mut right, current_parent.runtime);
    same_fields(&left, &right)
        && same_prepared_home_views(expected_parent.home.as_ref(), current_parent.home.as_ref())
        && compare_lineage(expected, Some(held))
}
