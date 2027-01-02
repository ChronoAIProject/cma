use cma_core_store::agent_stop_runtime::rules::stopped_carry_parent;
use vstd::prelude::*;

verus! {

fn carry_checks_the_returned_sandbox_and_owner() {
    let exact = stopped_carry_parent("same", "owner", "same", "owner");
    let sandbox = stopped_carry_parent("foreign", "owner", "same", "owner");
    let owner = stopped_carry_parent("same", "foreign", "same", "owner");
    proof { reveal_strlit("same"); reveal_strlit("owner"); reveal_strlit("foreign"); }
    assert(exact && !sandbox && !owner); // checks stopped_carry_parent_rule with stopped_carry_parent_client::carry_checks_the_returned_sandbox_and_owner in stop_runtime::a_revive_carries_only_its_sandbox_and_owner
}

}
