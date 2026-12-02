use cma_runtime_policy::{Freshness, RuntimeSwitchKey, SnapshotVersion, SourceMode};
use serde::Serialize;
use uuid::Uuid;

#[derive(Serialize)]
pub(super) struct Readback<'a> {
    pub catalog_version: u16,
    pub catalog_digest: &'static str,
    pub process_instance: Uuid,
    pub startup_snapshot_id: Uuid,
    pub observed_at: &'a str,
    pub process_uptime_ms: u64,
    pub deployment: Deployment,
    pub startup: Startup<'a>,
    pub runtime: Runtime<'a>,
    pub coverage: Coverage,
}

#[derive(Serialize)]
pub(super) struct Deployment {
    // S2 has no controller attestation source. Make a verified generation
    // impossible to construct at this boundary.
    pub generation: (),
    pub binding: Binding,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Binding {
    Unknown,
}

#[derive(Serialize)]
pub(super) struct Startup<'a> {
    pub digest: &'a str,
    pub captured_at: &'a str,
    pub coverage: &'a crate::snapshot::Coverage,
}

#[derive(Serialize)]
pub(super) struct Runtime<'a> {
    pub source: SourceMode,
    pub version: Option<&'a SnapshotVersion>,
    pub freshness: Freshness,
    pub source_age_ms: Option<u64>,
    pub observed_at: &'a str,
    pub effective_digest: String,
    pub values: Vec<Value>,
}

#[derive(Serialize)]
pub(super) struct Value {
    pub key: RuntimeSwitchKey,
    pub value: bool,
    pub source: SourceMode,
    pub decision: Decision,
}

#[derive(Serialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(super) enum Decision {
    Allowed,
    Denied,
    NotApplicable,
}

#[derive(Serialize)]
pub(super) struct Coverage {
    pub complete_for_keys: Vec<RuntimeSwitchKey>,
    pub unknown_keys: Vec<RuntimeSwitchKey>,
    pub reason_codes: Vec<CoverageReason>,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum CoverageReason {
    RuntimeKeysOnly,
    StartupCoverageIncomplete,
    RuntimeKeyUnavailable,
}
