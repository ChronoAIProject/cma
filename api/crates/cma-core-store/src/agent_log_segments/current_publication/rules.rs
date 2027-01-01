//! Which publication attests the current Agent, and for whom.
use crate::{
    agent_log_reader_rules::{
        bounded_read_bytes, publication_witness_count, publication_witness_is_older,
    },
    agent_log_segments::capture_point_context::PointFormat,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Only a segmented log has publications.
#[cfg_attr(verus_keep_ghost, verus_spec(segmented =>
    ensures publication_source_rule(format, segmented),
))]
pub fn witness_source(format: PointFormat) -> bool {
    matches!(format, PointFormat::Segmented)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WitnessStep {
    Newest,
    Older,
    Refuse,
}

/// The first row is the newest receipt. Any further row must have an older head.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures publication_witness_step_rule(newest, observed, step),
))]
pub fn witness_step(newest: Option<i64>, observed: i64) -> WitnessStep {
    match newest {
        None => WitnessStep::Newest,
        Some(newest) if publication_witness_is_older(newest, observed) => WitnessStep::Older,
        Some(_) => WitnessStep::Refuse,
    }
}

/// A proof serves only the database and the Agent it was captured from.
/// Each pair is the captured value and the current one.
#[cfg_attr(verus_keep_ghost, verus_spec(current =>
    requires forall |left: &'a A, right: &'a A| #[trigger] equal.requires((left, right)),
    ensures publication_proof_current_rule(database, agents, equal, current),
))]
pub fn proof_current<'a, A, F: Fn(&'a A, &'a A) -> bool>(
    database: (&str, &str),
    agents: (&'a A, &'a A),
    equal: F,
) -> bool {
    database.0 == database.1 && equal(agents.0, agents.1)
}

/// The newest receipt and one older witness are read, each within its byte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    ensures publication_witness_row_rule(seen, bytes, limit, admitted),
))]
pub fn witness_row_admitted(seen: u8, bytes: usize, limit: usize) -> bool {
    publication_witness_count(seen) && bounded_read_bytes(0, bytes, limit).is_some()
}
