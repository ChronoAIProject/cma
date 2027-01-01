use cma_core_store::agent_control_transaction::restart_dispatch::rules::dispatch_guard;
use vstd::prelude::*;

verus! {
fn first_open_adds_the_exact_position_and_all_exclusions() {
    let first = dispatch_guard("agent", Some((7, 9)));
    let repeated = dispatch_guard("agent", None);
    proof {
        reveal_strlit("agent"); reveal_strlit("restarting");
        reveal_strlit("channel_reuse_cleanup_execution"); reveal_strlit("channel_history_seal");
        reveal_strlit("control_restart_dispatch_v1");
    }
    let ghost registers_only_the_first_open_position = first.agent@ == "agent"@ && first.status@ == "restarting"@
        && first.position == Some((7, 9))
        && (first.absent matches Some(fields)
        && fields@[0]@ == "channel_reuse_cleanup_execution"@
        && fields@[1]@ == "channel_history_seal"@
        && fields@[2]@ == "control_restart_dispatch_v1"@)
        && repeated.absent is None && repeated.position is None;
    assert(registers_only_the_first_open_position); // checks restart_dispatch_guard_rule with restart_dispatch_guard_client::first_open_adds_the_exact_position_and_all_exclusions in restart_dispatch_record::a_new_open_is_recorded_with_its_agent
}
}
