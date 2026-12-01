//! Strict evidence records shared by the finite qualification runner and offline validator.
use super::{required_option, Commit, Id, Int, Ns, Sha, UInt, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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
pub enum ImageRole {
    #[serde(rename = "am")]
    Am,
    #[serde(rename = "runtime_standard")]
    RuntimeStandard,
    #[serde(rename = "runtime_desktop")]
    RuntimeDesktop,
    #[serde(rename = "journey_probe")]
    JourneyProbe,
    #[serde(rename = "gateway")]
    Gateway,
    #[serde(rename = "web")]
    Web,
    #[serde(rename = "runtime_fault")]
    RuntimeFault,
    #[serde(rename = "runtime_good_update")]
    RuntimeGoodUpdate,
    #[serde(rename = "runtime_previous")]
    RuntimePrevious,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Image {
    pub role: ImageRole,
    pub digest: Sha,
    pub source_commit: Commit,
    #[serde(deserialize_with = "required_option")]
    pub runtime_contract: Option<UInt>,
    pub witness: Artifact,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Replica {
    pub r#ref: Id,
    pub process_ref: Id,
    pub image_digest: Sha,
    pub cpu_capacity_millicores: UInt,
    pub memory_limit_bytes: UInt,
    pub build_ref: Artifact,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum ModelMode {
    #[serde(rename = "loopback")]
    Loopback,
    #[serde(rename = "live")]
    Live,
    #[serde(rename = "none")]
    None,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum ChannelMode {
    #[serde(rename = "signed_ingress")]
    SignedIngress,
    #[serde(rename = "none")]
    None,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum WarmKind {
    #[serde(rename = "none")]
    None,
    #[serde(rename = "standard")]
    Standard,
    #[serde(rename = "desktop")]
    Desktop,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Fixture {
    pub fixture_id: Id,
    pub owner_ref: Id,
    pub model_mode: ModelMode,
    #[serde(deserialize_with = "required_option")]
    pub provider_ref: Option<Id>,
    pub channel_mode: ChannelMode,
    pub warm_kind: WarmKind,
    #[serde(deserialize_with = "required_option")]
    pub owner_limit: Option<UInt>,
    pub manifest_ref: Artifact,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum CaseClass {
    #[serde(rename = "sla")]
    Sla,
    #[serde(rename = "fault")]
    Fault,
    #[serde(rename = "workload")]
    Workload,
    #[serde(rename = "conformance")]
    Conformance,
    #[serde(rename = "realism")]
    Realism,
    #[serde(rename = "warmup")]
    Warmup,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PlanCase {
    pub case_id: Id,
    pub row_id: Row,
    pub variant: Id,
    pub population: Id,
    pub class: CaseClass,
    pub fixture_id: Id,
    pub ordinal: UInt,
    pub max_observation_ns: Ns,
    pub expected_fault_kinds: Vec<FaultKind>,
    pub scenario_offset_tolerance_ns: Ns,
    pub max_observation_gap_ns: Ns,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum CpuBasis {
    #[serde(rename = "provisioned_capacity")]
    ProvisionedCapacity,
    #[serde(rename = "cpu_request")]
    CpuRequest,
    #[serde(rename = "cpu_limit")]
    CpuLimit,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum ClockOrderPolicy {
    #[serde(rename = "conservative")]
    Conservative,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub nearest_rank: bool,
    pub min_sla_attempts: UInt,
    pub min_fault_trials: UInt,
    pub min_live_realism_per_row: UInt,
    pub cpu_basis: CpuBasis,
    pub cpu_basis_approval: Artifact,
    pub memory_growth_limit_bps: UInt,
    pub memory_slope_limit_bytes_per_hour: UInt,
    pub memory_policy_approval: Artifact,
    pub clock_order_policy: ClockOrderPolicy,
    #[serde(deserialize_with = "required_option")]
    pub deadline_interpretation_ref: Option<Artifact>,
    pub cas_conflict_policy_ref: Artifact,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum SchemaVersion {
    #[serde(rename = "alv2-k8s-evidence-v1")]
    Alv2K8sEvidenceV1,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Purpose {
    #[serde(rename = "full_gate")]
    FullGate,
    #[serde(rename = "row_diagnostic")]
    RowDiagnostic,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Lane {
    #[serde(rename = "local-cma-v2")]
    LocalCmaV2,
    #[serde(rename = "staging")]
    Staging,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum PreflightStatus {
    #[serde(rename = "ready")]
    Ready,
    #[serde(rename = "blocked")]
    Blocked,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum CandidatePhase {
    #[serde(rename = "candidate_phase2")]
    CandidatePhase2,
    #[serde(rename = "staging_candidate")]
    StagingCandidate,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum ReadyPath {
    #[serde(rename = "/readyz")]
    Readyz,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Unset {
    #[serde(rename = "unset")]
    Unset,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Preflight {
    pub status: PreflightStatus,
    pub phase: CandidatePhase,
    pub ready_path: ReadyPath,
    pub mongo_replica_set: bool,
    pub migration_ref: Artifact,
    pub batch_renewal_override: Unset,
    pub runtime_contract: UInt,
    pub operator_status_ref: Artifact,
    pub endpoint_refs: Vec<Id>,
    pub lane_scope_ref: Id,
    pub fixture_capacity_ref: Artifact,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Namespaces {
    pub control: Id,
    pub sandbox: Id,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema_version: SchemaVersion,
    pub run_id: Id,
    pub purpose: Purpose,
    pub lane: Lane,
    pub candidate_commit: Commit,
    pub runner_sha: Commit,
    pub producer_ref: Id,
    pub operator_ref: Id,
    pub source_plan_sha256: Sha,
    pub interface_plan_sha256: Sha,
    pub rules_sha256: Sha,
    pub seed: Ns,
    pub operator_authorization_ref: Artifact,
    pub wave_approval_ref: Artifact,
    pub preflight: Preflight,
    pub images: Vec<Image>,
    pub replicas: Vec<Replica>,
    pub clocks: Vec<Clock>,
    pub fixtures: Vec<Fixture>,
    pub policy: Policy,
    pub cases: Vec<PlanCase>,
    pub started_utc: Utc,
    pub monotonic_origin_ns: Ns,
    pub namespaces: Namespaces,
    pub mongo_db: Id,
    pub strict_redlines_ms: BTreeMap<String, BTreeMap<String, f64>>,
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

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum FaultKind {
    #[serde(rename = "am_abrupt_loss")]
    AmAbruptLoss,
    #[serde(rename = "rolling_restart")]
    RollingRestart,
    #[serde(rename = "runtime_response_uncertain")]
    RuntimeResponseUncertain,
    #[serde(rename = "runtime_authority_conformance")]
    RuntimeAuthorityConformance,
    #[serde(rename = "issuer_delayed")]
    IssuerDelayed,
    #[serde(rename = "scheduling_pending")]
    SchedulingPending,
    #[serde(rename = "runtime_bad_target")]
    RuntimeBadTarget,
    #[serde(rename = "runtime_start_exit")]
    RuntimeStartExit,
    #[serde(rename = "fixture_setup_failure")]
    FixtureSetupFailure,
    #[serde(rename = "controlled_agent_activity")]
    ControlledAgentActivity,
    #[serde(rename = "runtime_unavailable")]
    RuntimeUnavailable,
    #[serde(rename = "stream_reconnect_drain")]
    StreamReconnectDrain,
    #[serde(rename = "credential_issuance_failure")]
    CredentialIssuanceFailure,
    #[serde(rename = "agent_start_failure")]
    AgentStartFailure,
    #[serde(rename = "saved_session_invalid")]
    SavedSessionInvalid,
    #[serde(rename = "lifecycle_contention")]
    LifecycleContention,
    #[serde(rename = "outbox_compensation_replay")]
    OutboxCompensationReplay,
    #[serde(rename = "outbox_alert_observation")]
    OutboxAlertObservation,
    #[serde(rename = "provider_finality_observation")]
    ProviderFinalityObservation,
    #[serde(rename = "other_approved")]
    OtherApproved,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum FaultStatus {
    #[serde(rename = "observed")]
    Observed,
    #[serde(rename = "not_reached")]
    NotReached,
    #[serde(rename = "unavailable")]
    Unavailable,
    #[serde(rename = "cleanup_failed")]
    CleanupFailed,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum FaultPhase {
    #[serde(rename = "final")]
    Final,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Fault {
    pub schema_version: SchemaVersion,
    pub run_id: Id,
    pub manifest_sha256: Sha,
    pub case_id: Id,
    pub sample_id: Id,
    pub fault_id: Id,
    pub kind: FaultKind,
    pub subject_refs: Vec<Id>,
    pub operator_ref: Id,
    pub scope_ref: Id,
    pub fixture_ref: Id,
    pub status: FaultStatus,
    pub begin: Event,
    #[serde(deserialize_with = "required_option")]
    pub observed: Option<Event>,
    #[serde(deserialize_with = "required_option")]
    pub end: Option<Event>,
    pub outcome_code: Id,
    pub evidence_refs: Vec<Artifact>,
    #[serde(deserialize_with = "required_option")]
    pub restoration_ref: Option<Artifact>,
    pub row: Row,
    pub utc: Utc,
    pub mono_ns: Ns,
    pub action: Id,
    pub phase: FaultPhase,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Stage {
    #[serde(rename = "before")]
    Before,
    #[serde(rename = "terminal")]
    Terminal,
    #[serde(rename = "settled")]
    Settled,
    #[serde(rename = "followup")]
    Followup,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Coverage {
    #[serde(rename = "complete")]
    Complete,
    #[serde(rename = "partial")]
    Partial,
    #[serde(rename = "unavailable")]
    Unavailable,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum ReconcileStatus {
    #[serde(rename = "observed")]
    Observed,
    #[serde(rename = "partial")]
    Partial,
    #[serde(rename = "unavailable")]
    Unavailable,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Reconcile {
    pub schema_version: SchemaVersion,
    pub run_id: Id,
    pub manifest_sha256: Sha,
    pub case_id: Id,
    pub sample_id: Id,
    pub reconcile_id: Id,
    pub subject_ref: Id,
    pub stage: Stage,
    pub coverage: Coverage,
    pub scope_ref: Id,
    pub witness: Witness,
    pub included_refs: Vec<Id>,
    pub excluded_refs: Vec<Id>,
    pub facts: BTreeMap<String, Fact>,
    pub row: Row,
    pub utc: Utc,
    pub mono_ns: Ns,
    pub authority: Domain,
    pub status: ReconcileStatus,
    pub expected: BTreeMap<String, FactValue>,
    pub observed: BTreeMap<String, FactValue>,
}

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
