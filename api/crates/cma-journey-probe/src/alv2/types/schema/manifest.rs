//! Frozen run plan: candidate images, replicas, fixtures, policy and cases.
use super::*;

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
