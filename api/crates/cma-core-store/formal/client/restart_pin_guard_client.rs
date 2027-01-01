use cma_core_store::agent_control_transaction::restart_pin::rules::{
    pin_deadline, running_restart_guard,
};
use vstd::prelude::*;

verus! {
fn a_running_restart_pins_its_exact_owner_and_position() {
    let row = running_restart_guard("agent", "owner", 7);
    proof { reveal_strlit("agent"); reveal_strlit("owner"); reveal_strlit("restarting"); }
    let ghost names_the_exact_running_restart = row.agent@ == "agent"@ && row.owner@ == "owner"@
        && row.revision == 7 && row.status@ == "restarting"@;
    assert(names_the_exact_running_restart); // checks restart_running_row_rule with restart_pin_guard_client::a_running_restart_pins_its_exact_owner_and_position in restart_pin::the_effect_of_a_running_restart_is_pinned_once
}

fn the_entire_rollback_allowance_precedes_the_deadline() {
    let cutoff = pin_deadline(7000, 4000);
    let underflow = pin_deadline(i64::MIN, 1);
    let invalid = pin_deadline(7000, -1);
    assert(cutoff == Some(3000) && underflow is None && invalid is None); // checks restart_pin_deadline_rule with restart_pin_guard_client::the_entire_rollback_allowance_precedes_the_deadline in restart_pin::the_effect_of_a_running_restart_is_pinned_once
}
}
