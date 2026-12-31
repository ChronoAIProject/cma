use cma_sandbox_domain::status::AgentStatus;
use layer2_core::sandbox::store::pause_child::{pause_child, pause_child_plan, PauseChildRecord};

verus! {

pub fn check_pause_child(status: AgentStatus, agent_owner: &str, sandbox_owner: &str, active_turn: Option<u64>, timeout: bool) {
    let actual = pause_child(status, agent_owner, sandbox_owner, active_turn, timeout);
    proof {
        if actual is Park {
            assert(status is Ready || status is Working || status is WaitingApproval);
            assert(agent_owner@ == sandbox_owner@);
        }
        reveal_strlit("a");
        reveal_strlit("b");
    }
    let starting = pause_child(AgentStatus::Starting, "a", "a", None, false);
    assert(starting is Preserve); // checks pause_child_result with check_pause_child in pause_child_preserves_startup_and_preparked_agents_and_refuses_inexact_ownership
    let running = pause_child(AgentStatus::Working, "a", "a", Some(9), true);
    assert(running is Park);
    let foreign = pause_child(AgentStatus::Starting, "b", "a", Some(9), true);
    assert(foreign is ForeignOwner);
    let still_holds_turn = pause_child(AgentStatus::Paused, "a", "a", None, true);
    assert(still_holds_turn is ActiveTurn);
}

pub fn check_pause_child_plan(first: &u8, middle: &u8, last: &u8) {
    let records = [
        PauseChildRecord { status: AgentStatus::Ready, owner: "a", turn: None, timeout_present: false, row: first },
        PauseChildRecord { status: AgentStatus::Starting, owner: "b", turn: None, timeout_present: false, row: middle },
        PauseChildRecord { status: AgentStatus::Paused, owner: "a", turn: None, timeout_present: false, row: last },
    ];
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let steps = pause_child_plan(&records, "a");
    assert(steps@.len() == 3); // checks pause_child_plan_result with check_pause_child_plan in pause_child_plan_keeps_every_row_and_refusal_in_input_order
    assert(steps@[0].row == first && steps@[0].action is Park);
    assert(steps@[1].row == middle && steps@[1].action is ForeignOwner);
    assert(steps@[2].row == last && steps@[2].action is Preserve);
}

} // verus!
