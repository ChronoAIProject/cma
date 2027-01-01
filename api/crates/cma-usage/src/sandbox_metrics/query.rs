use serde::{Deserialize, Serialize};

use crate::report_validation::{self, QueryMessage, QueryRefusal};

use super::{MetricsError, Result};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("query_spec.rs");
pub use crate::report_validation::GroupBy;
pub use cma_sandbox_domain::status::SandboxStatus as Status;

pub use crate::range::Range;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filters {
    pub owner: Option<String>,
    pub statuses: Vec<Status>,
    pub runtime_version: Option<String>,
    pub sandbox_id: Option<String>,
    pub agent_id: Option<String>,
    pub search: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Default)]
pub struct ReportInput {
    pub from: Option<u64>,
    pub to: Option<u64>,
    pub step_seconds: Option<u64>,
    pub filters: Filters,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportQuery {
    pub from: u64,
    pub to: u64,
    pub step_seconds: u64,
    pub filters: Filters,
}
impl ReportQuery {
    pub fn range(&self) -> Range {
        Range {
            from: self.from,
            to: self.to,
        }
    }
    // formal: core — Pass the query endpoints and clock sample to the finalization rule. | report_validation::finalized_range
    pub fn effective_range(&self, now: u64) -> Range {
        report_validation::finalized_range(self.from, self.to, now)
    }
}
impl ReportInput {
    // formal: core — Preserve the admitted report and use the checked search and status rules. | Rust String and SandboxStatus boundary | Normalize the search and project the canonical status ranks. | sandbox_metrics::query::prepare_metrics_report
    pub fn validate(self, now: u64) -> Result<ReportQuery> {
        let mut query = prepare_metrics_report(self, now)?;
        query.filters.search = query.filters.search.trim().to_lowercase();
        report_validation::normalized_search(
            query.filters.search.as_bytes(),
            report_validation::blank_text(&query.filters.search),
        )?;
        let ranks: Vec<_> = query
            .filters
            .statuses
            .iter()
            .copied()
            .map(status_rank)
            .collect();
        query.filters.statuses = report_validation::canonical_status_ranks(&ranks)
            .into_iter()
            .map(|rank| STATUS_ORDER[usize::from(rank)])
            .collect();
        Ok(query)
    }
}

/// Bind the report request and return its original filters with the admitted window.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metrics_report_rule(self_input, now, result)))]
#[doc(hidden)]
pub fn prepare_metrics_report(
    self_input: ReportInput,
    now: u64,
) -> std::result::Result<ReportQuery, QueryRefusal> {
    let filters = &self_input.filters;
    let identity = report_validation::ReportIdentity {
        sandbox: filters.sandbox_id.as_ref().map(String::as_str),
        agent: filters.agent_id.as_ref().map(String::as_str),
        owner: filters.owner.as_ref().map(String::as_str),
        runtime: filters.runtime_version.as_ref().map(String::as_str),
    };
    let prepared = report_validation::prepare_report_input(
        self_input.from,
        self_input.to,
        now,
        self_input.step_seconds,
        &identity,
    );
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(report_identity_preserved(&self_input.filters, identity));
        assert(exists |witness: report_validation::ReportIdentity<'_>|
            #[trigger] report_identity_preserved(&self_input.filters, witness)
            && prepare_report_input_rule(self_input.from, self_input.to, now, self_input.step_seconds,
                &witness, prepared));
    }
    match prepared {
        Ok((range, step)) => Ok(ReportQuery {
            from: range.from,
            to: range.to,
            step_seconds: step,
            filters: self_input.filters,
        }),
        Err(refusal) => Err(refusal),
    }
}

// The report key predates the SandboxStatus declaration order.
const STATUS_ORDER: [Status; 9] = [
    Status::Provisioning,
    Status::Active,
    Status::Pausing,
    Status::Paused,
    Status::Reviving,
    Status::Rotating,
    Status::Retiring,
    Status::Retired,
    Status::Failed,
];

// formal: no decision — Every status has one fixed report rank.
fn status_rank(status: Status) -> u8 {
    match status {
        Status::Provisioning => 0,
        Status::Active => 1,
        Status::Pausing => 2,
        Status::Paused => 3,
        Status::Reviving => 4,
        Status::Rotating => 5,
        Status::Retiring => 6,
        Status::Retired => 7,
        Status::Failed => 8,
    }
}

// formal: core — Convert the identifier and prefix to UTF-8 byte slices. | report_validation::opaque_id_bytes
pub fn opaque_id(value: &str, prefix: &str) -> bool {
    report_validation::opaque_id_bytes(value.as_bytes(), prefix.as_bytes())
}

impl From<QueryRefusal> for MetricsError {
    // formal: core — Bind the selected message and rendered payload to the public error variant. | Rust String formatting boundary | Own the literal or format the exact minimum step. | sandbox_metrics::query::public_query_error
    fn from(refusal: QueryRefusal) -> Self {
        public_query_error(refusal.message(), str::to_owned, |minimum| {
            format!(
                "step_seconds must be an allowed day-dividing multiple; minimum {minimum} seconds."
            )
        })
    }
}

/// Return the public error category and render only the payload selected by the refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires query_renderers_ready(message, literal, step),
    ensures public_query_error_rule(message, literal, step, result)
))]
#[doc(hidden)]
pub fn public_query_error(
    message: QueryMessage,
    literal: impl FnOnce(&'static str) -> String,
    step: impl FnOnce(u64) -> String,
) -> MetricsError {
    match message {
        QueryMessage::Invalid(text) => MetricsError::Invalid(literal(text)),
        QueryMessage::Step(minimum) => MetricsError::Invalid(step(minimum)),
        QueryMessage::Forbidden => MetricsError::Forbidden,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    Name,
    Owner,
    Status,
    #[default]
    LastActivityAt,
    CpuMeanCores,
    MemoryMeanBytes,
    DiskLatestBytes,
    AllocatedCpuCoreHours,
    AllocatedMemoryGibHours,
    AllocatedDiskGibHours,
}
impl Sort {
    pub const ALL: [Self; 10] = [
        Self::Name,
        Self::Owner,
        Self::Status,
        Self::LastActivityAt,
        Self::CpuMeanCores,
        Self::MemoryMeanBytes,
        Self::DiskLatestBytes,
        Self::AllocatedCpuCoreHours,
        Self::AllocatedMemoryGibHours,
        Self::AllocatedDiskGibHours,
    ];
    pub fn key(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Owner => "owner",
            Self::Status => "status",
            Self::LastActivityAt => "last_activity_at",
            Self::CpuMeanCores => "cpu_mean_cores",
            Self::MemoryMeanBytes => "memory_mean_bytes",
            Self::DiskLatestBytes => "disk_latest_bytes",
            Self::AllocatedCpuCoreHours => "allocated_cpu_core_hours",
            Self::AllocatedMemoryGibHours => "allocated_memory_gib_hours",
            Self::AllocatedDiskGibHours => "allocated_disk_gib_hours",
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    Asc,
    #[default]
    Desc,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PageQuery {
    pub limit: Option<u16>,
    pub cursor: Option<String>,
    pub sort: Sort,
    pub order: Order,
}
impl PageQuery {
    // formal: core — Convert the cursor to its byte length and project the owner sort tag. | report_validation::page_limit
    pub fn validate(&self, admin: bool) -> Result<u16> {
        Ok(report_validation::page_limit(
            self.limit,
            self.cursor.as_ref().map(String::len),
            self.sort == Sort::Owner,
            admin,
        )?)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Metric {
    Cpu,
    Memory,
    Disk,
}
impl Metric {
    pub fn index(self) -> usize {
        match self {
            Self::Cpu => 0,
            Self::Memory => 1,
            Self::Disk => 2,
        }
    }
    pub fn unit(self) -> &'static str {
        if self == Self::Cpu {
            "cores"
        } else {
            "bytes"
        }
    }
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SeriesQuery {
    pub metric: Metric,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub group_by: GroupBy,
    pub series_id: Option<String>,
    pub top: Option<u16>,
}
impl SeriesQuery {
    // formal: core — series_query_limit binds the series fields, and MetricsError::from renders the typed refusal. | sandbox_metrics::query::series_query_limit
    pub fn validate(&self, admin: bool) -> Result<usize> {
        Ok(series_query_limit(self, admin)?)
    }
}

/// Enforce series selection using the grouping, count and exact optional series ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metrics_series_rule(query, admin, result)))]
#[doc(hidden)]
pub fn series_query_limit(
    query: &SeriesQuery,
    admin: bool,
) -> std::result::Result<usize, QueryRefusal> {
    let id = query.series_id.as_ref().map(String::as_str);
    report_validation::series_limit(
        query.group_by,
        query.top,
        report_validation::optional_bytes(id),
        report_validation::optional_blank(id),
        admin,
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Default)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(default, deny_unknown_fields))]
pub struct OwnerQuery {
    pub search: String,
    pub limit: Option<u16>,
    pub cursor: Option<String>,
}
impl OwnerQuery {
    // formal: core — owner_query_limit binds the owner fields, and MetricsError::from renders the typed refusal. | sandbox_metrics::query::owner_query_limit
    pub fn validate(&self) -> Result<u16> {
        Ok(owner_query_limit(self)?)
    }
}

/// Enforce the prefix and pagination limits using the original query fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metrics_owner_rule(query, result)))]
#[doc(hidden)]
pub fn owner_query_limit(query: &OwnerQuery) -> std::result::Result<u16, QueryRefusal> {
    let search = query.search.as_str();
    let cursor_bytes = match &query.cursor {
        Some(cursor) => Some(cursor.as_str().as_bytes().len()),
        None => None,
    };
    report_validation::owner_limit(
        search.as_bytes(),
        report_validation::blank_text(search),
        query.limit,
        cursor_bytes,
    )
}

#[derive(Default, Serialize, Deserialize)]
#[serde(remote = "Filters", rename = "Filters", default, deny_unknown_fields)]
struct FiltersWire {
    owner: Option<String>,
    statuses: Vec<Status>,
    runtime_version: Option<String>,
    sandbox_id: Option<String>,
    agent_id: Option<String>,
    search: String,
}

impl Serialize for Filters {
    // formal: no decision — Serialize the existing values through the wire definition.
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        FiltersWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for Filters {
    // formal: no decision — Deserialize the existing wire fields without normalization.
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        FiltersWire::deserialize(deserializer)
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(
    remote = "ReportInput",
    rename = "ReportInput",
    default,
    deny_unknown_fields
)]
struct ReportInputWire {
    from: Option<u64>,
    to: Option<u64>,
    step_seconds: Option<u64>,
    filters: Filters,
}

impl Serialize for ReportInput {
    // formal: no decision — Serialize the existing values through the wire definition.
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        ReportInputWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for ReportInput {
    // formal: no decision — Deserialize the existing wire fields without normalization.
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        ReportInputWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "ReportQuery", rename = "ReportQuery", deny_unknown_fields)]
struct ReportQueryWire {
    from: u64,
    to: u64,
    step_seconds: u64,
    filters: Filters,
}

impl Serialize for ReportQuery {
    // formal: no decision — Serialize the existing values through the wire definition.
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        ReportQueryWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for ReportQuery {
    // formal: no decision — Deserialize the existing wire fields without normalization.
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        ReportQueryWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Metric", rename = "Metric", rename_all = "snake_case")]
enum MetricWire {
    Cpu,
    Memory,
    Disk,
}

impl Serialize for Metric {
    // formal: no decision — Serialize the existing values through the wire definition.
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        MetricWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for Metric {
    // formal: no decision — Deserialize the existing wire fields without normalization.
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        MetricWire::deserialize(deserializer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_filter_keeps_canonical_query_order_and_rejects_retired_values() {
        let input: ReportInput = serde_json::from_str(
            r#"{"filters":{"statuses":["failed","active","retired","paused","active"]}}"#,
        )
        .unwrap();
        let query = input.validate(1_800_000_000).unwrap();
        assert_eq!(
            query.filters.statuses,
            [
                Status::Active,
                Status::Paused,
                Status::Retired,
                Status::Failed
            ],
        );
        for retired in ["installing", "credential_rotating"] {
            let input = serde_json::json!({"filters": {"statuses": [retired]}});
            assert!(serde_json::from_value::<ReportInput>(input).is_err());
        }
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for SeriesQuery { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for SeriesQuery { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for OwnerQuery { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for OwnerQuery { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
