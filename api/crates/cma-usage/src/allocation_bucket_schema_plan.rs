//! Ordered allocation bucket schema operations and the original lease identity.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("allocation_bucket_schema_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const COLLECTION: &str = "sandbox_usage_allocation_buckets_v1";

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum Lane {
    Live,
    Backfill,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl Lane {
    #[cfg_attr(verus_keep_ghost, verus_spec(key => ensures lane_key_rule(self, key)))]
    pub fn key(self) -> &'static str {
        match self {
            Self::Live => "allocation-buckets-v1:live",
            Self::Backfill => "allocation-buckets-v1:backfill",
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(label => ensures lane_label_rule(self, label)))]
    pub fn label(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Backfill => "backfill",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct IndexDefinition {
    pub collection: &'static str,
    pub first: (&'static str, i32),
    pub second: Option<(&'static str, i32)>,
    pub unique: bool,
    pub ttl: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SchemaStep {
    Collection(&'static str),
    Index(IndexDefinition),
}

#[cfg_attr(verus_keep_ghost, verus_spec(steps => ensures allocation_bucket_schema_rule(steps@)))]
pub fn allocation_bucket_schema() -> [SchemaStep; 3] {
    [
        SchemaStep::Collection(COLLECTION),
        SchemaStep::Index(IndexDefinition {
            collection: COLLECTION,
            first: ("sandbox_id", 1),
            second: Some(("day", 1)),
            unique: true,
            ttl: false,
        }),
        SchemaStep::Index(IndexDefinition {
            collection: COLLECTION,
            first: ("expires_at", 1),
            second: None,
            unique: false,
            ttl: true,
        }),
    ]
}

#[cfg_attr(verus_keep_ghost, verus_spec(lanes => ensures allocation_bucket_lanes_rule(lanes@)))]
pub fn allocation_bucket_lanes() -> [Lane; 2] {
    [Lane::Live, Lane::Backfill]
}

#[cfg_attr(verus_keep_ghost, verus_spec(keys => ensures allocation_bucket_control_keys_rule(keys@)))]
pub fn allocation_bucket_control_keys() -> [&'static str; 2] {
    let lanes = allocation_bucket_lanes();
    [lanes[0].key(), lanes[1].key()]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ControlSeed {
    pub key: &'static str,
    pub version: i64,
    pub generation: i64,
    pub lease_until_ms: i64,
    pub next_at_ms: i64,
    pub holder: &'static str,
    pub upsert: bool,
    pub multi: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(seed => ensures allocation_bucket_seed_rule(lane, seed)))]
pub fn allocation_bucket_seed(lane: Lane) -> ControlSeed {
    ControlSeed {
        key: lane.key(),
        version: 1,
        generation: 0,
        lease_until_ms: 0,
        next_at_ms: 0,
        holder: "",
        upsert: true,
        multi: false,
    }
}
