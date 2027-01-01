verus! {

pub open spec fn switch_name_membership_rule(key: &str, names: Seq<&str>, present: bool) -> bool {
    present == (exists|i: int| 0 <= i < names.len() && (#[trigger] names[i])@ == key@)
}

pub open spec fn startup_gate_rule(flags: &StartupGateInputs, refusal: Option<&str>) -> bool {
    let observation = !flags.agent_shared_observation || flags.agui_bounded_replay;
    let batch = !flags.sandbox_batched_reads || flags.sandbox_snapshot_reads;
    let ingress = !flags.coordinated_ingress || (flags.retained_json && flags.bounded_raw_output
        && flags.bounded_permission_state && flags.bounded_live_fragments);
    match refusal {
        None => observation && batch && ingress,
        Some(message) => (!observation && message@
            == "CHRONO_AGENT_SHARED_OBSERVATION_ENABLED requires CHRONO_AGUI_BOUNDED_REPLAY_ENABLED"@)
            || (observation && !batch && message@
                == "CHRONO_SANDBOX_BATCHED_READS_ENABLED requires CHRONO_SANDBOX_SNAPSHOT_READS_ENABLED"@)
            || (observation && batch && !ingress && message@
                == "CHRONO_INGRESS_COORDINATOR_ENABLED requires JSON retention, raw output, permission and live fragment bounds"@),
    }
}

pub open spec fn lower_hex(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn sandbox_id_rule(value: Seq<u8>, valid: bool) -> bool {
    valid == (value.len() == 36 && value[0] == 115 && value[1] == 98 && value[2] == 120 && value[3] == 95
        && (forall|i: int| 4 <= i < value.len() ==> lower_hex(#[trigger] value[i])))
}

pub open spec fn machine_mode_rule(raw: Option<&str>, canonical_canary: bool, mode: Option<MachineUpdateMode>) -> bool {
    let disabled = match raw {
        None => true,
        Some(value) => value@ == "disabled"@,
    };
    let all = match raw { Some(value) => value@ == "all"@, None => false };
    let canary = raw.is_some() && !disabled && !all && canonical_canary;
    match mode {
        Some(MachineUpdateMode::Disabled) => disabled,
        Some(MachineUpdateMode::All) => all,
        Some(MachineUpdateMode::Canary) => canary,
        None => !disabled && !all && !canary,
    }
}

pub open spec fn machine_includes_rule(
    mode: MachineUpdateMode, matches_canary: bool, included: bool,
) -> bool {
    included == (matches!(mode, MachineUpdateMode::All)
        || (matches_canary && matches!(mode, MachineUpdateMode::Canary)))
}

pub open spec fn part_conflict_rule(already_bundled: bool, conflict: bool) -> bool {
    conflict <==> already_bundled
}

pub open spec fn standalone_conflict_rule(numbered: bool, standalone: bool, conflict: bool) -> bool {
    conflict <==> numbered && standalone
}

pub open spec fn bundle_setting_kind_rule(
    text: bool, current: bool, old: bool, kind: BundleSettingKind,
) -> bool {
    match kind {
        BundleSettingKind::String => text,
        BundleSettingKind::Boolean => !text && current,
        BundleSettingKind::Retired => !text && !current && old,
        BundleSettingKind::Unsupported => !text && !current && !old,
    }
}

pub open spec fn bundle_value_rule<T>(standalone: Option<T>, bundled: Option<T>, value: Option<T>) -> bool {
    &&& (standalone.is_some() ==> value == standalone)
    &&& (standalone.is_none() ==> value == bundled)
}

pub open spec fn machine_mode_label_rule(mode: MachineUpdateMode, label: &str) -> bool {
    (mode is Disabled && label@ == "disabled"@)
        || (mode is Canary && label@ == "canary"@)
        || (mode is All && label@ == "all"@)
}

pub open spec fn machine_canary_match_rule(requested: Option<u128>, expected: u128, matches: bool) -> bool {
    matches == (requested is Some && requested->0 == expected)
}

}
