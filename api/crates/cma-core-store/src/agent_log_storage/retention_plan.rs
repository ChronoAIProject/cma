//! Plans for the conservative Agent log retention scan.

use crate::agent_log_reader_rules::{old_agent_for_sidecars, sidecar_field};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retention_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const HEADS: &str = "agent_log_heads";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PROJECTIONS: &str = "agent_log_projections";

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetentionScan<'a> {
    pub either: &'static str,
    pub owners: [&'static str; 2],
    pub sandbox: &'a str,
    pub id: &'static str,
    pub schema: &'static str,
    pub markers: [&'static str; 3],
    pub include: i32,
    pub batch: u32,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_log_retention_scan(sandbox, result)))]
pub fn scan(sandbox: &str) -> RetentionScan<'_> {
    RetentionScan {
        either: "$or",
        owners: ["sandbox_id", "record.sandbox_id"],
        sandbox,
        id: "_id",
        schema: "document_schema_version",
        markers: [
            "agent_log_format",
            "agent_log_incarnation",
            "agent_log_head_revision",
        ],
        include: 1,
        batch: 16,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ObservedSchema {
    Missing,
    Int32(i32),
    Int64(i64),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_spec(agent => ensures agent_log_retention_row(schema, markers, id, agent)))]
pub fn probe_agent(
    schema: ObservedSchema,
    markers: (bool, bool, bool),
    id: Option<&str>,
) -> Option<&str> {
    let legacy = matches!(
        schema,
        ObservedSchema::Missing | ObservedSchema::Int32(1) | ObservedSchema::Int64(1)
    );
    old_agent_for_sidecars(legacy, markers.0 || markers.1 || markers.2, id)
}

/// What the scan does at its present position.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ScanStep<'a> {
    Retain,
    Release,
    Probe(&'a str),
}

// Rule — Keep on a witness or on a row that is not clearly legacy. Release only after the last row without a witness.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures agent_log_retention_scan_step(witness, row, step)))]
pub fn scan_step(
    witness: bool,
    row: Option<(ObservedSchema, (bool, bool, bool), Option<&str>)>,
) -> ScanStep<'_> {
    if witness {
        return ScanStep::Retain;
    }
    match row {
        None => ScanStep::Release,
        Some((schema, markers, id)) => match probe_agent(schema, markers, id) {
            Some(agent) => ScanStep::Probe(agent),
            None => ScanStep::Retain,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SidecarStep<'a> {
    Keep,
    Complete,
    Probe {
        collection: &'a str,
        field: &'static str,
        projection: (&'static str, i32),
        next: usize,
    },
}

// Rule — Begin each Agent at the first sidecar, with no witness yet.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures agent_log_retention_first(sidecars@, global_policy, step)))]
pub fn first_sidecar<'a>(sidecars: &[&'a str], global_policy: &str) -> SidecarStep<'a> {
    next_sidecar(sidecars, 0, global_policy, false)
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures agent_log_retention_step(sidecars@, start, global_policy, found, step)))]
pub fn next_sidecar<'a>(
    sidecars: &[&'a str],
    start: usize,
    global_policy: &str,
    found: bool,
) -> SidecarStep<'a> {
    if found {
        return SidecarStep::Keep;
    }
    let mut index = start;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant !found, start <= index,
            forall |i: int| start <= i < index && i < sidecars.len() ==> sidecars@[i]@ == global_policy@,
        decreases sidecars.len() as int - index as int
    ))]
    while index < sidecars.len() {
        let name = sidecars[index];
        if let Some(field) = sidecar_field(name, global_policy, HEADS, PROJECTIONS) {
            let next = index + 1;
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!found);
                assert(start <= next as int - 1 < sidecars@.len());
                assert(sidecars@[index as int]@ == name@);
                assert(name@ != global_policy@);
                assert(HEADS@ == "agent_log_heads"@);
                assert(PROJECTIONS@ == "agent_log_projections"@);
                assert(field@ == (if name@ == HEADS@ || name@ == PROJECTIONS@ { "_id"@ } else { "agent_id"@ }));
                assert forall |prior: int| start <= prior < next as int - 1 implies sidecars@[prior]@ == global_policy@ by {
                    assert(prior < sidecars.len());
                }
            }
            let step = SidecarStep::Probe {
                collection: name,
                field,
                projection: ("_id", 1),
                next,
            };
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(agent_log_retention_step(sidecars@, start, global_policy, found, step));
            }
            return step;
        }
        index += 1;
    }
    SidecarStep::Complete
}
