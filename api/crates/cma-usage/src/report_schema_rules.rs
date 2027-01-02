//! Ordered setup of the reporting catalog, page indexes and control records.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_schema_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReportSchemaPhase {
    CollectionExpiry,
    JobsAndRows,
    SortedRows,
    Charts,
    Bindings,
    MetricRollups,
    AllocationRollups,
}

#[cfg_attr(verus_keep_ghost, verus_spec(phases => ensures report_schema_order_rule(phases@)))]
pub fn report_schema_order() -> [ReportSchemaPhase; 7] {
    use ReportSchemaPhase::*;
    [
        CollectionExpiry,
        JobsAndRows,
        SortedRows,
        Charts,
        Bindings,
        MetricRollups,
        AllocationRollups,
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReportIndexOptions {
    pub unique: bool,
    pub expiry_seconds: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(options => ensures report_index_options_rule(unique, ttl, options)))]
pub fn report_index_options(unique: bool, ttl: bool) -> ReportIndexOptions {
    ReportIndexOptions {
        unique,
        expiry_seconds: if ttl { Some(0) } else { None },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReportSortPair<'a> {
    pub sort: &'a str,
    pub directions: [i32; 2],
    pub presence_direction: i32,
}

#[cfg_attr(verus_keep_ghost, verus_spec(pair => ensures report_sort_pair_rule(sort, &pair)))]
pub fn report_sort_pair(sort: &str) -> ReportSortPair<'_> {
    ReportSortPair {
        sort,
        directions: [1, -1],
        presence_direction: 1,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReportControlSeed<'a> {
    pub key: &'a str,
    pub version: i64,
    pub revision: i64,
    pub lease_until: i64,
    pub holder: &'static str,
    pub upsert: bool,
    pub multi: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(seed => ensures report_control_seed_rule(key, &seed)))]
pub fn report_control_seed(key: &str) -> ReportControlSeed<'_> {
    ReportControlSeed {
        key,
        version: 1,
        revision: 0,
        lease_until: 0,
        holder: "",
        upsert: true,
        multi: false,
    }
}
