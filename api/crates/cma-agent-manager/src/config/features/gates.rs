use crate::feature_validation::strict_switch;

pub(super) const RETIREMENT_CAPTURE: &str = "CHRONO_NATIVE_RETIREMENT_CAPTURE_ENABLED";

pub(super) const WORKSPACE_PREPARE_OBSERVATIONS: &str =
    "CHRONO_WORKSPACE_PREPARE_OBSERVATIONS_ENABLED";

/// Rollout gates graduated to default-on after their rollout completed in
/// every environment. Unset means enabled; an explicit `false` remains the
/// emergency off-switch, and any other value keeps the strict-boolean error.
/// No startup validation ties these gates to another setting.
pub const GRADUATED: &[&str] = &[
    "CHRONO_AGENT_CONTROL_WRITE_COORDINATION_ENABLED",
    "CHRONO_COMMAND_RECONCILE_PACING_ENABLED",
    "CHRONO_OWNERSHIP_CLEANUP_PACING_ENABLED",
    "CHRONO_SANDBOX_NATIVE_CLAIM_GUARD_ENABLED",
    "CHRONO_V2_UI_TRANSPORT_ENABLED",
];

/// Read one strict boolean rollout gate. Unset is off unless it graduated.
pub fn flag(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    key: &str,
) -> Result<bool, String> {
    flag_with_default(lookup, key, GRADUATED.contains(&key))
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

pub(super) fn validate_startup(flags: &super::FeatureFlags) -> Result<(), String> {
    if flags.agent_shared_observation && !flags.agui_bounded_replay {
        return Err(
            "CHRONO_AGENT_SHARED_OBSERVATION_ENABLED requires CHRONO_AGUI_BOUNDED_REPLAY_ENABLED"
                .into(),
        );
    }
    if flags.sandbox_batched_reads && !flags.sandbox_snapshot_reads {
        return Err(
            "CHRONO_SANDBOX_BATCHED_READS_ENABLED requires CHRONO_SANDBOX_SNAPSHOT_READS_ENABLED"
                .into(),
        );
    }
    if flags.coordinated_ingress
        && !(flags.retained_json
            && flags.bounded_raw_output
            && flags.bounded_permission_state
            && flags.bounded_live_fragments)
    {
        return Err("CHRONO_INGRESS_COORDINATOR_ENABLED requires JSON retention, raw output, permission and live fragment bounds".into());
    }
    Ok(())
}
