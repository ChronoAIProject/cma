//! Operator fault receipts and per-authority reconciliation records.
use super::*;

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
