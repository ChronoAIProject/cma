//! Validator report, checks and population statistics.
use super::*;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum CheckOperator {
    #[serde(rename = "eq")]
    Eq,
    #[serde(rename = "lt")]
    Lt,
    #[serde(rename = "le")]
    Le,
    #[serde(rename = "gt")]
    Gt,
    #[serde(rename = "ge")]
    Ge,
    #[serde(rename = "set_eq")]
    SetEq,
    #[serde(rename = "ordered")]
    Ordered,
    #[serde(rename = "complete")]
    Complete,
    #[serde(rename = "predicate")]
    Predicate,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub check_id: Id,
    pub verdict: Verdict,
    pub rule_ref: Id,
    pub operator: CheckOperator,
    #[serde(deserialize_with = "required_option")]
    pub expected: Option<FactValue>,
    #[serde(deserialize_with = "required_option")]
    pub observed: Option<FactValue>,
    #[serde(deserialize_with = "required_option")]
    pub unit: Option<Id>,
    pub reason_code: Id,
    pub sample_ids: Vec<Id>,
    pub evidence_refs: Vec<Artifact>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Stats {
    pub population: Id,
    pub metric: Id,
    pub n_planned: UInt,
    pub n: UInt,
    pub n_failed: UInt,
    pub n_missing: UInt,
    pub n_warmup: UInt,
    #[serde(deserialize_with = "required_option")]
    pub p50_ns: Option<Ns>,
    #[serde(deserialize_with = "required_option")]
    pub p95_ns: Option<Ns>,
    #[serde(deserialize_with = "required_option")]
    pub max_ns: Option<Ns>,
    #[serde(deserialize_with = "required_option")]
    pub min_ns: Option<Ns>,
    #[serde(deserialize_with = "required_option")]
    pub p50_ms: Option<f64>,
    #[serde(deserialize_with = "required_option")]
    pub p95_ms: Option<f64>,
    #[serde(deserialize_with = "required_option")]
    pub max_ms: Option<f64>,
    #[serde(deserialize_with = "required_option")]
    pub min_ms: Option<f64>,
    pub checks: Vec<Check>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RowReport {
    pub row_id: Row,
    pub verdict: Verdict,
    pub planned_cases: UInt,
    pub completed_cases: UInt,
    pub failed_cases: UInt,
    pub blocked_cases: UInt,
    pub realism_pass_count: UInt,
    pub populations: Vec<Stats>,
    pub checks: Vec<Check>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FileDigest {
    pub path: Id,
    pub sha256: Sha,
    pub records: UInt,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReportCoverage {
    pub rows_required: UInt,
    pub rows_reported: UInt,
    pub rows_passed: UInt,
    pub rows_failed: UInt,
    pub rows_blocked: UInt,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub schema_version: SchemaVersion,
    pub run_id: Id,
    pub lane: Lane,
    pub purpose: Purpose,
    pub candidate_commit: Commit,
    pub manifest_sha256: Sha,
    pub validator_sha256: Sha,
    pub rules_sha256: Sha,
    pub input_digests: Vec<FileDigest>,
    pub coverage: ReportCoverage,
    pub global_verdict: Verdict,
    pub global_checks: Vec<Check>,
    pub rows: Vec<RowReport>,
    #[serde(deserialize_with = "required_option")]
    pub cleanup_ref: Option<Artifact>,
    pub review_payload_sha256: Sha,
    pub finished_utc: Utc,
}
