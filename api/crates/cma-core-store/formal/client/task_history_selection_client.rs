use cma_core_store::agent_task_status::rules::{selected_task_entry, GapRange, TaskEvent};
use vstd::prelude::*;

verus! {

fn task_history_uses_its_agent_and_exclusive_gap() {
    let range = Some(GapRange { after: 2, before: 4 });
    let own = selected_task_entry("own", "own", 3, TaskEvent::Gap, range);
    let foreign = selected_task_entry("own", "other", 3, TaskEvent::Gap, range);
    let lower = selected_task_entry("own", "own", 2, TaskEvent::Gap, range);
    let upper = selected_task_entry("own", "own", 4, TaskEvent::Gap, range);
    let other_kind = selected_task_entry("own", "own", 3, TaskEvent::Created, range);
    let latest = selected_task_entry("own", "own", 3, TaskEvent::Created, None);
    let unrelated = selected_task_entry("own", "own", 3, TaskEvent::Other, None);
    proof { reveal_strlit("own"); reveal_strlit("other"); }
    assert(own && !foreign && !lower && !upper && !other_kind && latest && !unrelated); // checks selected_task_entry_rule with task_history_selection_client::task_history_uses_its_agent_and_exclusive_gap in agent_task_status::a_ready_agent_is_read_with_up_to_three_lookups
}

}
