use cma_core_store::sandbox_transactions::stop_settlement::{
    stop_effect_matches, StopAuthority, StopEffect,
};
use vstd::prelude::*;

verus! {

fn stop_requires_the_current_fence_and_no_live_processes(
    authority: StopAuthority, observed: StopEffect,
) {
    let arbitrary = stop_effect_matches(authority, observed);
    let current = StopAuthority {
        sandbox: "sandbox", workspace: "workspace", origin_fence: 3,
        write_fence: 7, effect: "stop", agent: "agent",
    };
    let exact = StopEffect {
        sandbox: "sandbox", workspace: Some("workspace"), origin_fence: 3,
        authority_fence: 7, effect: "stop", slot: "agent", live_processes: 0,
    };
    let accepted = stop_effect_matches(current, exact);
    let stale_fence = stop_effect_matches(current, StopEffect { authority_fence: 3, ..exact });
    let missing_workspace = stop_effect_matches(current, StopEffect { workspace: None, ..exact });
    let still_running = stop_effect_matches(current, StopEffect { live_processes: 1, ..exact });
    assert(accepted && !stale_fence && !missing_workspace && !still_running && (arbitrary ==> observed.origin_fence == authority.origin_fence && observed.authority_fence == authority.write_fence && observed.live_processes == 0)); // checks stop_effect_matches_result with stop_settlement_client::stop_requires_the_current_fence_and_no_live_processes in stop_settlement::stop_accepts_only_an_exact_zero_process_receipt
}

}
