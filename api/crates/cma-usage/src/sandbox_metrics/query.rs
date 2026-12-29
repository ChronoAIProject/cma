use serde::{Deserialize, Serialize};

use crate::report_validation::{self, QueryRefusal};

use super::{MetricsError, Result};
pub use crate::report_validation::GroupBy;
pub use cma_sandbox_domain::status::SandboxStatus as Status;

pub use crate::range::Range;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Filters {
    pub owner: Option<String>,
    pub statuses: Vec<Status>,
    pub runtime_version: Option<String>,
    pub sandbox_id: Option<String>,
    pub agent_id: Option<String>,
    pub search: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ReportInput {
    pub from: Option<u64>,
    pub to: Option<u64>,
    pub step_seconds: Option<u64>,
    pub filters: Filters,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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
    // formal: open — Prove field wiring, validation order and status projection around Unicode trimming and lowercase. | report_query_validation::report_filter_normalization_and_precedence
    pub fn validate(mut self, now: u64) -> Result<ReportQuery> {
        let (range, step) =
            report_validation::report_window_and_step(self.from, self.to, now, self.step_seconds)?;
        let owner = self.filters.owner.as_deref();
        let runtime = self.filters.runtime_version.as_deref();
        report_validation::filter_identity(
            self.filters.sandbox_id.as_deref().map(str::as_bytes),
            self.filters.agent_id.as_deref().map(str::as_bytes),
            owner.map(str::as_bytes),
            blank(owner),
            runtime.map(str::as_bytes),
            blank(runtime),
        )?;

        self.filters.search = self.filters.search.trim().to_lowercase();
        report_validation::normalized_search(
            self.filters.search.as_bytes(),
            self.filters.search.trim().is_empty(),
        )?;
        let ranks: Vec<_> = self
            .filters
            .statuses
            .iter()
            .copied()
            .map(status_rank)
            .collect();
        self.filters.statuses = report_validation::canonical_status_ranks(&ranks)
            .into_iter()
            .map(|rank| STATUS_ORDER[usize::from(rank)])
            .collect();
        Ok(ReportQuery {
            from: range.from,
            to: range.to,
            step_seconds: step,
            filters: self.filters,
        })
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

// formal: no decision — Every status has one fixed report rank. | report_query_validation::report_filter_normalization_and_precedence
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

// formal: open — Prove the absent-value case and the mapping of Rust Unicode whitespace to the blank-text property. | report_query_validation::report_filter_normalization_and_precedence
fn blank(value: Option<&str>) -> bool {
    value.is_some_and(|value| value.trim().is_empty())
}

impl From<QueryRefusal> for MetricsError {
    // formal: open — Prove the exact refusal variant and text mapping around the formatted step minimum. | report_query_validation::report_filter_normalization_and_precedence
    fn from(refusal: QueryRefusal) -> Self {
        let text = match refusal {
            QueryRefusal::Range => "Use a past half-open UTC range of at most 30 days.",
            QueryRefusal::Resolution => "No supported chart resolution.",
            QueryRefusal::Step(minimum) => {
                return Self::Invalid(format!(
                "step_seconds must be an allowed day-dividing multiple; minimum {minimum} seconds."
            ))
            }
            QueryRefusal::Resource => "Invalid resource ID.",
            QueryRefusal::OwnerOrRuntime => "Invalid owner or runtime version.",
            QueryRefusal::Search => {
                "Search must be a literal name or ID prefix of at most 128 characters."
            }
            QueryRefusal::Page => "Use a valid cursor and limit from 1 through 200.",
            QueryRefusal::Forbidden => return Self::Forbidden,
            QueryRefusal::Series => "Invalid series selection; top must be from 1 through 20.",
            QueryRefusal::OwnerSearch => {
                "Owner search must be a literal prefix of at most 128 characters."
            }
            QueryRefusal::Options => "Invalid filter option query.",
        };
        Self::Invalid(text.into())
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeriesQuery {
    pub metric: Metric,
    #[serde(default)]
    pub group_by: GroupBy,
    pub series_id: Option<String>,
    pub top: Option<u16>,
}
impl SeriesQuery {
    // formal: open — Prove the exact series inputs and refusal mapping around Unicode blank classification. | report_validation::series_limit
    pub fn validate(&self, admin: bool) -> Result<usize> {
        let id = self.series_id.as_deref();
        Ok(report_validation::series_limit(
            self.group_by,
            self.top,
            id.map(str::as_bytes),
            blank(id),
            admin,
        )?)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OwnerQuery {
    pub search: String,
    pub limit: Option<u16>,
    pub cursor: Option<String>,
}
impl OwnerQuery {
    // formal: open — Prove the exact owner search, limit, cursor and refusal mapping around Unicode blank classification. | report_validation::owner_limit
    pub fn validate(&self) -> Result<u16> {
        Ok(report_validation::owner_limit(
            self.search.as_bytes(),
            self.search.trim().is_empty(),
            self.limit,
            self.cursor.as_ref().map(String::len),
        )?)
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
