use super::super::{AUDITS, EVIDENCE, HEADS, PROJECTIONS, PUBLICATIONS, SEGMENTS};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("route_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CollectionRoute {
    Heads,
    Seals,
    Publications,
    Projections,
    Evidence,
    Audits,
    AgentDatabase,
}

/// Identify the configured handle or the original Agent database fallback.
#[cfg_attr(verus_keep_ghost, verus_spec(route =>
    ensures segment_collection_route_rule(name@, route),
))]
pub fn select(name: &str) -> CollectionRoute {
    if name == HEADS {
        CollectionRoute::Heads
    } else if name == SEGMENTS {
        CollectionRoute::Seals
    } else if name == PUBLICATIONS {
        CollectionRoute::Publications
    } else if name == PROJECTIONS {
        CollectionRoute::Projections
    } else if name == EVIDENCE {
        CollectionRoute::Evidence
    } else if name == AUDITS {
        CollectionRoute::Audits
    } else {
        CollectionRoute::AgentDatabase
    }
}
