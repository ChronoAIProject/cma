//! Plain-data startup rules for rollout settings.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_gate_decision_spec.rs");

// Rule — Match an exact configuration key in a fixed switch list.
#[cfg_attr(verus_keep_ghost, verus_spec(present => ensures switch_name_membership_rule(key, names@, present)))]
pub fn contains_switch_name(key: &str, names: &[&str]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= names.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] names@[i])@ != key@,
        decreases names.len() - index
    ))]
    while index < names.len() {
        if names[index] == key {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(names@[index as int]@ == key@);
            }
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StartupGateInputs {
    pub agent_shared_observation: bool,
    pub agui_bounded_replay: bool,
    pub sandbox_batched_reads: bool,
    pub sandbox_snapshot_reads: bool,
    pub coordinated_ingress: bool,
    pub retained_json: bool,
    pub bounded_raw_output: bool,
    pub bounded_permission_state: bool,
    pub bounded_live_fragments: bool,
}

// Rule — Report the first unsatisfied prerequisite in observation, batched reads, then ingress order.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures startup_gate_rule(flags, refusal)))]
pub fn startup_gate_refusal(flags: &StartupGateInputs) -> Option<&'static str> {
    if flags.agent_shared_observation && !flags.agui_bounded_replay {
        return Some(
            "CHRONO_AGENT_SHARED_OBSERVATION_ENABLED requires CHRONO_AGUI_BOUNDED_REPLAY_ENABLED",
        );
    }
    if flags.sandbox_batched_reads && !flags.sandbox_snapshot_reads {
        return Some(
            "CHRONO_SANDBOX_BATCHED_READS_ENABLED requires CHRONO_SANDBOX_SNAPSHOT_READS_ENABLED",
        );
    }
    if flags.coordinated_ingress
        && !(flags.retained_json
            && flags.bounded_raw_output
            && flags.bounded_permission_state
            && flags.bounded_live_fragments)
    {
        return Some("CHRONO_INGRESS_COORDINATOR_ENABLED requires JSON retention, raw output, permission and live fragment bounds");
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MachineUpdateMode {
    Disabled,
    Canary,
    All,
}

// Rule — Accept only Sandbox IDs with a lowercase 32-byte hexadecimal suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures sandbox_id_rule(value@, valid)))]
pub fn canonical_canary_id(value: &[u8]) -> bool {
    if value.len() != 36
        || value[0] != b's'
        || value[1] != b'b'
        || value[2] != b'x'
        || value[3] != b'_'
    {
        return false;
    }
    let mut index = 4;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant value.len() == 36, 4 <= index <= 36,
            value@[0] == 115, value@[1] == 98, value@[2] == 120, value@[3] == 95,
            forall|i: int| 4 <= i < index ==> lower_hex(#[trigger] value@[i]),
        decreases 36 - index
    ))]
    while index < 36 {
        let digit = value[index];
        if !matches!(digit, b'0'..=b'9' | b'a'..=b'f') {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Disable on absence, opt all Sandboxes in explicitly, or select a canonical canary.
#[cfg_attr(verus_keep_ghost, verus_spec(mode => ensures machine_mode_rule(raw, canonical_canary, mode)))]
pub fn machine_update_mode(raw: Option<&str>, canonical_canary: bool) -> Option<MachineUpdateMode> {
    let Some(value) = raw else {
        return Some(MachineUpdateMode::Disabled);
    };
    if value == "disabled" {
        Some(MachineUpdateMode::Disabled)
    } else if value == "all" {
        Some(MachineUpdateMode::All)
    } else if canonical_canary {
        Some(MachineUpdateMode::Canary)
    } else {
        None
    }
}

// Rule — Include every Sandbox in all mode and the exact selected Sandbox in canary mode.
#[cfg_attr(verus_keep_ghost, verus_spec(included => ensures machine_includes_rule(mode, matches_canary, included)))]
pub fn machine_update_includes(mode: MachineUpdateMode, matches_canary: bool) -> bool {
    match mode {
        MachineUpdateMode::Disabled => false,
        MachineUpdateMode::Canary => matches_canary,
        MachineUpdateMode::All => true,
    }
}

// Rule — Numbered entries can only introduce a new key.
#[cfg_attr(verus_keep_ghost, verus_spec(conflict => ensures part_conflict_rule(already_bundled, conflict)))]
pub fn numbered_part_conflicts(already_bundled: bool) -> bool {
    already_bundled
}

// Rule — A standalone variable conflicts only with an entry in a numbered part.
#[cfg_attr(verus_keep_ghost, verus_spec(conflict => ensures standalone_conflict_rule(numbered, standalone, conflict)))]
pub fn standalone_conflicts(numbered: bool, standalone: bool) -> bool {
    numbered && standalone
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BundleSettingKind {
    String,
    Boolean,
    Retired,
    Unsupported,
}

// Rule — String settings win, then current booleans, then retired booleans; others are unsupported.
#[cfg_attr(verus_keep_ghost, verus_spec(kind => ensures bundle_setting_kind_rule(text, current, old, kind)))]
pub fn bundle_setting_kind(text: bool, current: bool, old: bool) -> BundleSettingKind {
    if text {
        BundleSettingKind::String
    } else if current {
        BundleSettingKind::Boolean
    } else if old {
        BundleSettingKind::Retired
    } else {
        BundleSettingKind::Unsupported
    }
}

// Rule — Choose the standalone value when present; otherwise use the retained bundle value.
#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures bundle_value_rule(standalone, bundled, value)))]
pub fn bundle_value<T>(standalone: Option<T>, bundled: Option<T>) -> Option<T> {
    match standalone {
        Some(value) => Some(value),
        None => bundled,
    }
}

// Rule — Report the exact mode label for the selected rollout variant.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures machine_mode_label_rule(mode, label)))]
pub fn machine_update_label(mode: MachineUpdateMode) -> &'static str {
    match mode {
        MachineUpdateMode::Disabled => "disabled",
        MachineUpdateMode::Canary => "canary",
        MachineUpdateMode::All => "all",
    }
}

// Rule — Only a parsed Sandbox ID equal to the configured UUID matches the canary.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures machine_canary_match_rule(requested, expected, matches)))]
pub fn machine_canary_matches(requested: Option<u128>, expected: u128) -> bool {
    requested == Some(expected)
}
