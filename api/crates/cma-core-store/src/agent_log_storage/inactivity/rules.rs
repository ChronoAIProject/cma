//! Pure decisions for dormant Agent log progress and bounded source queries.

use super::super::{
    legacy_integrity_rules::{after_head, AfterHead},
    publication_read_plan::{tail_filter, TailFilter},
};
use crate::DOCUMENT_SCHEMA_VERSION;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// A dormant proof's tip must be present at the requested head.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures dormant_tip_matches(sequence, head, matches)))]
pub fn tip_matches(sequence: Option<u64>, head: u64) -> bool {
    match sequence {
        Some(sequence) => sequence == head,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProgressRead<P> {
    Quarantined,
    Missing,
    Decode(P),
}

#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures dormant_progress_read(quarantined, input, read)))]
pub fn read_progress<P>(quarantined: bool, input: Option<P>) -> ProgressRead<P> {
    if quarantined {
        return ProgressRead::Quarantined;
    }
    match input {
        None => ProgressRead::Missing,
        Some(value) => ProgressRead::Decode(value),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Version {
    pub condition: &'static str,
    pub in_types: &'static str,
    pub type_of: &'static str,
    pub source: &'static str,
    pub integer_types: [&'static str; 2],
    pub fallback: VersionFallback,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum VersionFallback {
    Null,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures dormant_version_projection(plan)))]
pub fn version() -> Version {
    Version {
        condition: "$cond",
        in_types: "$in",
        type_of: "$type",
        source: "$document_schema_version",
        integer_types: ["int", "long"],
        fallback: VersionFallback::Null,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Metadata {
    pub omit_id: (&'static str, i32),
    pub sequence: (&'static str, i32),
    pub schema: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Tip<'a> {
    pub identity: (&'static str, &'a str),
    pub sort: (&'static str, i32),
    pub hint: &'static str,
    pub metadata: Metadata,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures dormant_tip_query(agent, plan)))]
pub fn tip(agent: &str) -> Tip<'_> {
    Tip {
        identity: ("agent_id", agent),
        sort: ("seq", -1),
        hint: "agent_log_sequence",
        metadata: Metadata {
            omit_id: ("_id", 0),
            sequence: ("seq", 1),
            schema: "document_schema_version",
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SizeProjection {
    pub field: &'static str,
    pub long: &'static str,
    pub bson_size: &'static str,
    pub root: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures dormant_size_projection(plan)))]
pub fn size_projection() -> SizeProjection {
    SizeProjection {
        field: "bytes",
        long: "$toLong",
        bson_size: "$bsonSize",
        root: "$$ROOT",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PageSizes<'a> {
    pub filter: AfterHead<'a>,
    pub stages: [&'static str; 4],
    pub sort: (&'static str, i32),
    pub limit: i64,
    pub metadata: Metadata,
    pub bytes: SizeProjection,
    pub hint: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures dormant_page_sizes(agent, after, plan)))]
pub fn page_sizes(agent: &str, after: Option<i64>) -> PageSizes<'_> {
    PageSizes {
        filter: after_head(agent, after),
        stages: ["$match", "$sort", "$limit", "$project"],
        sort: ("seq", 1),
        limit: 128,
        metadata: Metadata {
            omit_id: ("_id", 0),
            sequence: ("seq", 1),
            schema: "document_schema_version",
        },
        bytes: size_projection(),
        hint: "agent_log_sequence",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PointSize<'a> {
    pub identity: (&'static str, &'a str),
    pub agent: (&'static str, &'a str),
    pub stages: [&'static str; 2],
    pub omit_id: (&'static str, i32),
    pub schema: &'static str,
    pub bytes: SizeProjection,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures dormant_point_size(id, agent, plan)))]
pub fn point_size<'a>(id: &'a str, agent: &'a str) -> PointSize<'a> {
    PointSize {
        identity: ("_id", id),
        agent: ("agent_id", agent),
        stages: ["$match", "$project"],
        omit_id: ("_id", 0),
        schema: "document_schema_version",
        bytes: size_projection(),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PageRows<'a> {
    pub filter: TailFilter<'a>,
    pub sort: i32,
    pub hint: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures dormant_page_rows(agent, first, last, plan)))]
pub fn page_rows(agent: &str, first: i64, last: i64) -> PageRows<'_> {
    PageRows {
        filter: tail_filter(agent, first, last),
        sort: 1,
        hint: "agent_log_sequence",
    }
}

/// A measured legacy row must use the current persisted schema.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures dormant_metadata_schema(observed, matches)))]
pub fn metadata_schema_matches(observed: Option<i64>) -> bool {
    match observed {
        Some(version) => version == DOCUMENT_SCHEMA_VERSION,
        None => false,
    }
}
