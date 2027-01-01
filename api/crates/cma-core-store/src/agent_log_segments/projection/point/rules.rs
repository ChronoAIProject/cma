#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReadPath<Budget> {
    Budgeted { budget: Budget },
    Point { snapshot: bool },
}

/// Use the caller's budget when present and otherwise keep the session concern.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures projection_read_path_rule(budget, snapshot, result),
))]
pub fn read_path<Budget>(budget: Option<Budget>, snapshot: bool) -> ReadPath<Budget> {
    match budget {
        Some(budget) => ReadPath::Budgeted { budget },
        None => ReadPath::Point { snapshot },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PointLookup<'a> {
    Projection {
        agent: &'a str,
    },
    Evidence {
        agent: &'a str,
        incarnation: &'a str,
        generation: &'a str,
        kind: &'a str,
        key: &'a str,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PointFilter<'a> {
    pub field: &'static str,
    pub value: &'a str,
}

/// Keep the exact ordered key for the requested type of recorded row.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures projection_point_key_rule(lookup, result@),
))]
pub fn filter_fields(lookup: PointLookup<'_>) -> Vec<PointFilter<'_>> {
    match lookup {
        PointLookup::Projection { agent } => vec![PointFilter {
            field: "_id",
            value: agent,
        }],
        PointLookup::Evidence {
            agent,
            incarnation,
            generation,
            kind,
            key,
        } => vec![
            PointFilter {
                field: "agent_id",
                value: agent,
            },
            PointFilter {
                field: "incarnation",
                value: incarnation,
            },
            PointFilter {
                field: "evidence_generation",
                value: generation,
            },
            PointFilter {
                field: "kind",
                value: kind,
            },
            PointFilter {
                field: "entity_key",
                value: key,
            },
        ],
    }
}
