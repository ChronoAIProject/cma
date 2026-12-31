//! Select the original MongoDB lane and related records for command claims.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("claim_query_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimRelation<'a> {
    Agent,
    Command(&'a str),
    Queue,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct QueueQuery<'a> {
    pub agent: &'a str,
    pub agent_field: &'static str,
    pub status_field: &'static str,
    pub statuses: [&'static str; 2],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RelatedQuery<'a> {
    Id(&'a str),
    Queued(QueueQuery<'a>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LaneJoin<'a> {
    pub agent: &'a str,
    pub id_field: &'static str,
    pub collection: &'static str,
    pub related: RelatedQuery<'a>,
    pub output: &'static str,
    pub unwind: &'static str,
    pub preserve_empty: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(query => ensures command_queue_filter_rule(agent, query)))]
pub fn queue_query(agent: &str) -> QueueQuery<'_> {
    QueueQuery {
        agent,
        agent_field: "agent_id",
        status_field: "status",
        statuses: ["queued", "waiting_action"],
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures claim_lane_join_rule(agent, target, plan)))]
pub fn lane_join<'a>(agent: &'a str, target: ClaimRelation<'a>) -> LaneJoin<'a> {
    let (collection, related) = match target {
        ClaimRelation::Agent => ("agents", RelatedQuery::Id(agent)),
        ClaimRelation::Command(command) => ("agent_commands", RelatedQuery::Id(command)),
        ClaimRelation::Queue => ("agent_commands", RelatedQuery::Queued(queue_query(agent))),
    };
    LaneJoin {
        agent,
        id_field: "_id",
        collection,
        related,
        output: "related",
        unwind: "$related",
        preserve_empty: true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum JoinedRecord<T> {
    Missing,
    Document(T),
    Malformed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum JoinedRefusal {
    Missing,
    Malformed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures optional_claim_record_rule(observed, result)))]
pub fn optional_record<T>(observed: JoinedRecord<T>) -> Result<Option<T>, JoinedRefusal> {
    match observed {
        JoinedRecord::Missing => Ok(None),
        JoinedRecord::Document(record) => Ok(Some(record)),
        JoinedRecord::Malformed => Err(JoinedRefusal::Malformed),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures required_claim_record_rule(observed, result)))]
pub fn required_record<T>(observed: JoinedRecord<T>) -> Result<T, JoinedRefusal> {
    match observed {
        JoinedRecord::Missing => Err(JoinedRefusal::Missing),
        JoinedRecord::Document(record) => Ok(record),
        JoinedRecord::Malformed => Err(JoinedRefusal::Malformed),
    }
}
