use cma_core_store::agent_worker_transaction::pending_adoption::staging::rules::admission_position;
use vstd::prelude::*;

verus! {
fn staging_keeps_every_observed_coordinate() {
    let row = admission_position("agent", 1, (7, 9, 4), "holder", "expires", 12u8);
    proof {
        reveal_strlit("agent"); reveal_strlit("holder"); reveal_strlit("expires");
    }
    let ghost keeps_observed_coordinates = row.agent@ == "agent"@ && row.schema == 1 && row.revision == 7
        && row.sequence == 9 && row.fence == 4 && row.holder@ == "holder"@
        && row.expires@ == "expires"@ && row.marker == 12;
    assert(keeps_observed_coordinates); // checks adoption_position_guard_rule with adoption_position_guard_client::staging_keeps_every_observed_coordinate in adoption_staging::a_first_admission_marks_only_the_unchanged_agent
}
}
