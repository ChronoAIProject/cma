use crate::feature_validation::strict_switch;
use crate::startup_gate_decision::{contains_switch_name, startup_gate_refusal, StartupGateInputs};

pub(super) const RETIREMENT_CAPTURE: &str = "CHRONO_NATIVE_RETIREMENT_CAPTURE_ENABLED";

pub(super) const WORKSPACE_PREPARE_OBSERVATIONS: &str =
    "CHRONO_WORKSPACE_PREPARE_OBSERVATIONS_ENABLED";

/// These rollout gates default on. Explicit false still turns them off.
pub const GRADUATED: &[&str] = &[
    "CHRONO_AGENT_CONTROL_WRITE_COORDINATION_ENABLED",
    "CHRONO_COMMAND_RECONCILE_PACING_ENABLED",
    "CHRONO_OWNERSHIP_CLEANUP_PACING_ENABLED",
    "CHRONO_SANDBOX_NATIVE_CLAIM_GUARD_ENABLED",
    "CHRONO_V2_UI_TRANSPORT_ENABLED",
];

/// Read one strict boolean rollout gate. Unset is off unless it graduated.
// formal: core — Read the gate with the proved graduation default and strict boolean grammar. | startup_gate_decision::contains_switch_name
pub fn flag(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    key: &str,
) -> Result<bool, String> {
    flag_with_default(lookup, key, contains_switch_name(key, GRADUATED))
}

// formal: core — Apply the strict switch rule after the configuration lookup. | feature_validation::strict_switch
pub(super) fn flag_with_default(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    key: &str,
    default: bool,
) -> Result<bool, String> {
    strict_switch(lookup(key)?.as_deref(), default)
        .ok_or_else(|| format!("{key} must be true or false"))
}
pub(super) const CREDENTIAL_RETIREMENT_RECEIPTS: &str = "CHRONO_CREDENTIAL_RETIREMENT_RECEIPTS";
pub(super) const RETIREMENT_REAUTHORIZATION: &str = "CHRONO_RETIREMENT_REAUTHORIZATION_ENABLED";

// formal: core — Project the nine feature flags into the proved dependency rule. | startup_gate_decision::startup_gate_refusal
pub(super) fn validate_startup(flags: &super::FeatureFlags) -> Result<(), String> {
    startup_gate_refusal(&StartupGateInputs {
        agent_shared_observation: flags.agent_shared_observation,
        agui_bounded_replay: flags.agui_bounded_replay,
        sandbox_batched_reads: flags.sandbox_batched_reads,
        sandbox_snapshot_reads: flags.sandbox_snapshot_reads,
        coordinated_ingress: flags.coordinated_ingress,
        retained_json: flags.retained_json,
        bounded_raw_output: flags.bounded_raw_output,
        bounded_permission_state: flags.bounded_permission_state,
        bounded_live_fragments: flags.bounded_live_fragments,
    })
    .map_or(Ok(()), |message| Err(message.into()))
}
