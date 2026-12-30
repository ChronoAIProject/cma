use cma_agent_manager::{audit_subject_valid, suggestion_target_separator};
use vstd::prelude::*;

verus! {

pub fn check_subject(raw: &str, trimmed: &str, has_control: bool) {
    let valid = audit_subject_valid(raw, trimmed, has_control);
    let clean = audit_subject_valid("service", "service", false);
    let leading = audit_subject_valid(" service", "service", false);
    let controls = audit_subject_valid("service", "service", true);
    proof { reveal_strlit("service"); reveal_strlit(" service"); }
    assert(valid == (1 <= raw.len() <= 256 && raw@ == trimmed@ && !has_control)); // checks audit_subject_rule as audit_subject_rule with process_selector_client::check_subject in process_config_boundary::audit_subject_keeps_exact_unicode_input
    assert(clean && !leading && !controls);
}

pub fn check_suggestion_pair(raw: &[u8]) {
    let actual = suggestion_target_separator(raw);
    let supplied = [
        115, 98, 120, 95, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48,
        48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48,
        48, 48, 48, 49, 44, 97, 103, 116, 95, 48, 48, 48, 48, 48, 48, 48,
        48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48,
        48, 48, 48, 48, 48, 48, 48, 48, 50,
    ];
    let good = suggestion_target_separator(&supplied);
    let empty = suggestion_target_separator(&[]);
    let ghost correct = raw.len() == 73 && raw@[36] == 44
        && raw@[0] == 115 && raw@[1] == 98 && raw@[2] == 120 && raw@[3] == 95
        && raw@[37] == 97 && raw@[38] == 103 && raw@[39] == 116 && raw@[40] == 95
        && (forall|i: int| 4 <= i < 36 || 41 <= i < 73
            ==> 48 <= #[trigger] raw@[i] <= 57 || 97 <= raw@[i] <= 102);
    let ghost expected = if correct { Some(36usize) } else { None };
    proof {
        assert(raw@.skip(37).take(4) =~= raw@.subrange(37, 41));
    }
    assert(actual == expected); // checks suggestion_target_rule as suggestion_target_rule with process_selector_client::check_suggestion_pair in process_config_boundary::staging_settings_keep_the_exact_environment_and_id_order
    proof {
        assert forall|i: int| 4 <= i < 36 || 41 <= i < 73 implies
            48 <= #[trigger] supplied@[i] <= 57 by {}
    }
    assert(good == Some(36) && empty.is_none());
}
}
