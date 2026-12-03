//! Strict evidence records shared by the finite qualification runner and offline validator.
use super::{required_option, Commit, Id, Int, Ns, Sha, UInt, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod manifest;
mod records;
mod report;
pub use manifest::*;
pub use records::*;
pub use report::*;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Row {
    #[serde(rename = "8.1-1A")]
    Row811A,
    #[serde(rename = "8.1-1B")]
    Row811B,
    #[serde(rename = "8.1-2")]
    Row812,
    #[serde(rename = "8.1-3")]
    Row813,
    #[serde(rename = "8.1-4")]
    Row814,
    #[serde(rename = "8.1-5")]
    Row815,
    #[serde(rename = "8.1-6")]
    Row816,
    #[serde(rename = "8.1-7")]
    Row817,
    #[serde(rename = "8.1-8")]
    Row818,
    #[serde(rename = "8.1-9")]
    Row819,
    #[serde(rename = "8.2-1")]
    Row821,
    #[serde(rename = "8.2-2")]
    Row822,
    #[serde(rename = "8.2-3")]
    Row823,
    #[serde(rename = "8.2-4")]
    Row824,
    #[serde(rename = "8.3-1")]
    Row831,
    #[serde(rename = "8.3-2")]
    Row832,
    #[serde(rename = "8.3-3")]
    Row833,
    #[serde(rename = "8.3-4")]
    Row834,
    #[serde(rename = "8.3-5")]
    Row835,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Domain {
    #[serde(rename = "M")]
    M,
    #[serde(rename = "R")]
    R,
    #[serde(rename = "K")]
    K,
    #[serde(rename = "N")]
    N,
    #[serde(rename = "G")]
    G,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Verdict {
    #[serde(rename = "PASS")]
    Pass,
    #[serde(rename = "FAIL")]
    Fail,
    #[serde(rename = "BLOCKED")]
    Blocked,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Source {
    #[serde(rename = "runner")]
    Runner,
    #[serde(rename = "mongo_majority")]
    MongoMajority,
    #[serde(rename = "runtime")]
    Runtime,
    #[serde(rename = "k8s_operator")]
    K8sOperator,
    #[serde(rename = "nyxid_audit")]
    NyxidAudit,
    #[serde(rename = "cmaeg_audit")]
    CmaegAudit,
    #[serde(rename = "service_metrics")]
    ServiceMetrics,
    #[serde(rename = "operator")]
    Operator,
    #[serde(rename = "validator")]
    Validator,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub path: String,
    pub sha256: Sha,
    #[serde(deserialize_with = "required_option")]
    pub locator: Option<Id>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Clock {
    pub id: Id,
    pub source: Source,
    pub incarnation_ref: Id,
    pub resolution_ns: Ns,
    pub alignment_error_ns: Ns,
    pub calibration_ref: Artifact,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Stamp {
    pub clock_id: Id,
    pub utc: Utc,
    #[serde(deserialize_with = "required_option")]
    pub mono_ns: Option<Ns>,
    pub uncertainty_ns: Ns,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Witness {
    pub source: Source,
    pub source_ref: Id,
    pub at: Stamp,
    pub artifact: Artifact,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub at: Stamp,
    pub witness: Witness,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum SubjectRole {
    #[serde(rename = "primary")]
    Primary,
    #[serde(rename = "replacement")]
    Replacement,
    #[serde(rename = "child")]
    Child,
    #[serde(rename = "control")]
    Control,
    #[serde(rename = "affected_operation")]
    AffectedOperation,
    #[serde(rename = "fixture_cohort")]
    FixtureCohort,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Subject {
    pub subject_ref: Id,
    pub role: SubjectRole,
    pub owner_ref: Id,
    pub resource_ref: Id,
    #[serde(deserialize_with = "required_option")]
    pub operation_ref: Option<Id>,
    #[serde(deserialize_with = "required_option")]
    pub parent_ref: Option<Id>,
    #[serde(deserialize_with = "required_option")]
    pub original_request_sha256: Option<Sha>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum AttemptOutcome {
    #[serde(rename = "response")]
    Response,
    #[serde(rename = "transport_error")]
    TransportError,
    #[serde(rename = "timeout")]
    Timeout,
    #[serde(rename = "cancelled")]
    Cancelled,
    #[serde(rename = "unknown")]
    Unknown,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Attempt {
    pub attempt_id: Id,
    pub ordinal: UInt,
    pub subject_ref: Id,
    #[serde(deserialize_with = "required_option")]
    pub replica_ref: Option<Id>,
    #[serde(deserialize_with = "required_option")]
    pub request_sha256: Option<Sha>,
    #[serde(deserialize_with = "required_option")]
    pub logical_key_sha256: Option<Sha>,
    pub dispatch: Stamp,
    #[serde(deserialize_with = "required_option")]
    pub finished: Option<Stamp>,
    #[serde(deserialize_with = "required_option")]
    pub http_status: Option<u16>,
    pub outcome: AttemptOutcome,
    #[serde(deserialize_with = "required_option")]
    pub receipt_sha256: Option<Sha>,
    pub resource_refs: Vec<Id>,
    pub witness: Witness,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum MeasureUnit {
    #[serde(rename = "ns")]
    Ns,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Measure {
    pub value: Ns,
    pub unit: MeasureUnit,
    pub start: Event,
    pub end: Event,
    pub witness: Witness,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Fact {
    pub value: FactValue,
    pub witness: Witness,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Execution {
    #[serde(rename = "completed")]
    Completed,
    #[serde(rename = "failed")]
    Failed,
    #[serde(rename = "timeout")]
    Timeout,
    #[serde(rename = "not_started")]
    NotStarted,
    #[serde(rename = "skipped")]
    Skipped,
    #[serde(rename = "unknown")]
    Unknown,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Sample {
    pub schema_version: SchemaVersion,
    pub run_id: Id,
    pub manifest_sha256: Sha,
    pub case_id: Id,
    pub sample_id: Id,
    pub variant: Id,
    pub population: Id,
    pub class: CaseClass,
    pub fixture_id: Id,
    pub execution: Execution,
    pub reason_code: Id,
    pub subjects: Vec<Subject>,
    pub attempts: Vec<Attempt>,
    pub events: BTreeMap<String, Event>,
    pub measurements: BTreeMap<String, Measure>,
    pub facts: BTreeMap<String, Fact>,
    pub metric_refs: Vec<Artifact>,
    pub fault_ids: Vec<Id>,
    pub reconcile_ids: Vec<Id>,
    pub raw_refs: Vec<Artifact>,
    pub row: Row,
    pub utc: Utc,
    pub mono_ns: Ns,
    #[serde(deserialize_with = "required_option")]
    pub elapsed_ms: Option<f64>,
    pub ok: bool,
    pub subject_observations: Vec<SubjectObservation>,
    pub observed_clocks: Vec<Clock>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SubjectObservation {
    pub subject_ref: Id,
    pub events: BTreeMap<String, Event>,
    pub measurements: BTreeMap<String, Measure>,
    pub facts: BTreeMap<String, Fact>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(untagged)]
pub enum FactValue {
    Bool(bool),
    Int(Int),
    Id(Id),
    Array(Vec<FactItem>),
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(untagged)]
pub enum FactItem {
    Int(Int),
    Id(Id),
}
