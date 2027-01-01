use cma_agent_manager::{
    bundle_part_number, bundle_setting_kind, bundle_value, part_value, canonical_canary_id, contains_switch_name, machine_update_includes,
    machine_update_label, machine_update_mode, numbered_part_conflicts, standalone_conflicts, startup_gate_refusal,
    BundleSettingKind, MachineUpdateMode, StartupGateInputs,
};
use vstd::prelude::*;

verus! {

pub fn check_graduated(key: &str) {
    let configured: &[&str] = &["default-on"];
    let default_on = contains_switch_name(key, configured);
    let known = contains_switch_name("default-on", configured);
    let ungraduated = contains_switch_name("default-off", configured);
    proof {
        reveal_strlit("default-on");
        reveal_strlit("default-off");
        assert(configured@[0]@ == "default-on"@);
        assert(forall|i: int| 0 <= i < configured.len() ==> (#[trigger] configured@[i])@ == "default-on"@);
    }
    assert(default_on == (key@ == "default-on"@)); // checks switch_name_membership_rule as switch_name_membership_rule with startup_client::check_graduated in startup_boundary::graduated_defaults_and_startup_refusals_preserve_precedence
    assert(known && !ungraduated);
}

pub fn check_startup(flags: &StartupGateInputs) {
    let result = startup_gate_refusal(flags);
    let all = StartupGateInputs {
        agent_shared_observation: true, agui_bounded_replay: true,
        sandbox_batched_reads: true, sandbox_snapshot_reads: true,
        coordinated_ingress: true, retained_json: true, bounded_raw_output: true,
        bounded_permission_state: true, bounded_live_fragments: true,
    };
    let accepted = startup_gate_refusal(&all);
    let failure = StartupGateInputs { agui_bounded_replay: false, bounded_raw_output: false, ..all };
    let refused = startup_gate_refusal(&failure);
    proof {
        reveal_strlit("CHRONO_AGENT_SHARED_OBSERVATION_ENABLED requires CHRONO_AGUI_BOUNDED_REPLAY_ENABLED");
    }
    assert(result.is_none() ==> !flags.coordinated_ingress || flags.bounded_raw_output); // checks startup_gate_rule as startup_gate_rule with startup_client::check_startup in startup_boundary::graduated_defaults_and_startup_refusals_preserve_precedence
    assert(accepted.is_none());
    assert(match refused { Some(message) => message@ == "CHRONO_AGENT_SHARED_OBSERVATION_ENABLED requires CHRONO_AGUI_BOUNDED_REPLAY_ENABLED"@, None => false });
}

pub fn check_canary(value: &[u8]) {
    let valid = canonical_canary_id(value);
    let literal: &[u8] = &[
        b's', b'b', b'x', b'_',
        b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a',
        b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a',
        b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a',
        b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a',
    ];
    let wrong: &[u8] = &[b's', b'b', b'x', b'_'];
    let accepted = canonical_canary_id(literal);
    let refused = canonical_canary_id(wrong);
    assert(valid ==> value.len() == 36 && value@[0] == 115); // checks sandbox_id_rule as sandbox_id_rule with startup_client::check_canary in startup_boundary::machine_update_modes_enforce_the_exact_canary
    proof {
        assert forall|i: int| 4 <= i < 36 implies {
            let b = #[trigger] literal@[i];
            48 <= b <= 57 || 97 <= b <= 102
        } by {};
    }
    assert(accepted && !refused);
}

pub fn check_mode(raw: Option<&str>, canary: bool) {
    let mode = machine_update_mode(raw, canary);
    let disabled = machine_update_mode(None, false);
    let all = machine_update_mode(Some("all"), false);
    let selected = machine_update_mode(Some("sbx_0123456789abcdef0123456789abcdef"), true);
    let invalid = machine_update_mode(Some("none"), false);
    proof {
        reveal_strlit("disabled");
        reveal_strlit("all");
        reveal_strlit("none");
        reveal_strlit("sbx_0123456789abcdef0123456789abcdef");
    }
    assert(raw.is_none() ==> matches!(mode, Some(MachineUpdateMode::Disabled))); // checks machine_mode_rule as machine_mode_rule with startup_client::check_mode in startup_boundary::machine_update_modes_enforce_the_exact_canary
    assert(match raw {
        Some(value) => (value@ == "all"@) == matches!(mode, Some(MachineUpdateMode::All)),
        None => true,
    });
    assert(matches!(mode, Some(MachineUpdateMode::Canary)) ==> canary && raw.is_some());
    assert(matches!(disabled, Some(MachineUpdateMode::Disabled)));
    assert(matches!(all, Some(MachineUpdateMode::All)));
    assert(matches!(selected, Some(MachineUpdateMode::Canary)));
    assert(invalid.is_none());
}

pub fn check_inclusion(mode: MachineUpdateMode, matches: bool) {
    let included = machine_update_includes(mode, matches);
    let all = machine_update_includes(MachineUpdateMode::All, false);
    let right = machine_update_includes(MachineUpdateMode::Canary, true);
    let wrong = machine_update_includes(MachineUpdateMode::Canary, false);
    let disabled = machine_update_includes(MachineUpdateMode::Disabled, true);
    assert(included == (matches!(mode, MachineUpdateMode::All) || (matches && matches!(mode, MachineUpdateMode::Canary)))); // checks machine_includes_rule as machine_includes_rule with startup_client::check_inclusion in startup_boundary::machine_update_modes_enforce_the_exact_canary
    assert(all && right && !wrong && !disabled);
}

pub fn check_part_conflict(present: bool) {
    let conflict = numbered_part_conflicts(present);
    let distinct = numbered_part_conflicts(false);
    let duplicate = numbered_part_conflicts(true);
    assert(conflict == present); // checks part_conflict_rule as part_conflict_rule with startup_client::check_part_conflict in startup_boundary::bundle_parts_keep_canonical_numbering_and_source_precedence
    assert(!distinct && duplicate);
}

pub fn check_standalone_conflict(numbered: bool, standalone: bool) {
    let conflict = standalone_conflicts(numbered, standalone);
    let base_override = standalone_conflicts(false, true);
    let duplicate = standalone_conflicts(true, true);
    let unique = standalone_conflicts(true, false);
    assert(conflict == (standalone && numbered)); // checks standalone_conflict_rule as standalone_conflict_rule with startup_client::check_standalone_conflict in startup_boundary::bundle_parts_keep_canonical_numbering_and_source_precedence
    assert(!base_override && duplicate && !unique);
}

pub fn check_part_number(raw: &[u8]) {
    let result = bundle_part_number(raw);
    let first_bytes: &[u8] = &[b'1'];
    let first = bundle_part_number(first_bytes);
    let zero = bundle_part_number(&[b'0']);
    let padded = bundle_part_number(&[b'0', b'1']);
    assert(match result { Some(n) => n > 0 && raw.len() <= 20, None => true }); // checks bundle_part_rule as bundle_part_rule with startup_client::check_part_number in startup_boundary::bundle_parts_keep_canonical_numbering_and_source_precedence
    proof {
        assert forall|i: int| 0 <= i < 1 implies 48 <= #[trigger] first_bytes@[i] <= 57 by {};
        reveal_with_fuel(part_value, 3);
        assert(first_bytes@[0] == 49);
        assert(part_value(first_bytes@, 0) == 0);
        assert(part_value(first_bytes@, 1) == 1);
    }
    assert(first == Some(1) && zero.is_none() && padded.is_none());
}

pub fn check_bundle_setting_kind(text: bool, current: bool, retired: bool) {
    let selected = bundle_setting_kind(text, current, retired);
    let precedence = bundle_setting_kind(true, true, true);
    let boolean = bundle_setting_kind(false, true, true);
    let old = bundle_setting_kind(false, false, true);
    let other = bundle_setting_kind(false, false, false);
    assert(matches!(selected, BundleSettingKind::String) == text); // checks bundle_setting_kind_rule as bundle_setting_kind_rule with startup_client::check_bundle_setting_kind in feature_bundles_report_empty_unknown_invalid_and_duplicate_entries
    assert(matches!(precedence, BundleSettingKind::String));
    assert(matches!(boolean, BundleSettingKind::Boolean));
    assert(matches!(old, BundleSettingKind::Retired));
    assert(matches!(other, BundleSettingKind::Unsupported));
}

pub fn check_bundle_value(standalone: Option<&str>, bundled: Option<&str>) {
    let chosen = bundle_value(standalone, bundled);
    let overridden = bundle_value(Some("true"), Some("false"));
    let fallback = bundle_value(None, Some("false"));
    let unavailable: Option<&str> = bundle_value(None, None);
    assert(standalone.is_some() ==> chosen == standalone); // checks bundle_value_rule as bundle_value_rule with startup_client::check_bundle_value in startup_boundary::bundle_parts_keep_canonical_numbering_and_source_precedence
    assert(overridden == Some("true") && fallback == Some("false") && unavailable.is_none());
}

pub fn check_mode_label(mode: MachineUpdateMode) {
    let label = machine_update_label(mode);
    let disabled = machine_update_label(MachineUpdateMode::Disabled);
    let canary = machine_update_label(MachineUpdateMode::Canary);
    let all = machine_update_label(MachineUpdateMode::All);
    proof { reveal_strlit("disabled"); reveal_strlit("canary"); reveal_strlit("all"); }
    assert((label@ == "disabled"@) == (mode is Disabled)); // checks machine_mode_label_rule as machine_mode_label_rule with startup_client::check_mode_label in startup_boundary::machine_update_modes_enforce_the_exact_canary
    assert((label@ == "canary"@) == (mode is Canary));
    assert((label@ == "all"@) == (mode is All));
    assert(disabled@ == "disabled"@ && canary@ == "canary"@ && all@ == "all"@ && canary@ != "disabled"@);
}

}
