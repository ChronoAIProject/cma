use cma_core_store::agent_worker_store::skill_claim::rules::{skill_due_guard, skill_parent_guard};
use vstd::prelude::*;

verus! {
fn a_skill_holds_its_own_active_parent() {
    let parent = skill_parent_guard("sandbox", "owner");
    proof { reveal_strlit("sandbox"); reveal_strlit("owner"); reveal_strlit("active"); }
    let ghost names_the_exact_active_parent = parent.sandbox@ == "sandbox"@ && parent.owner@ == "owner"@
        && parent.status@ == "active"@;
    assert(names_the_exact_active_parent); // checks skill_parent_guard_rule with skill_atomic_guards_client::a_skill_holds_its_own_active_parent in skill_claim_effects::a_claim_writes_its_parent_before_its_agent
}

fn only_the_last_pending_skill_is_selected() {
    let due = skill_due_guard("submitted");
    proof { reveal_strlit("submitted"); reveal_strlit("ready"); reveal_strlit("pending"); }
    let ghost selects_the_last_pending_skill = due.submit_at@ == "submitted"@ && due.agent_status@ == "ready"@
        && due.skill_index == -1 && due.skill_status@ == "pending"@;
    assert(selects_the_last_pending_skill); // checks skill_due_guard_rule with skill_atomic_guards_client::only_the_last_pending_skill_is_selected in skill_claim_effects::the_due_query_keeps_its_text
}
}
