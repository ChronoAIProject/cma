use cma_core_store::sandbox_transactions::stop_settlement::{
    stop_effect_matches, stop_runtime_evidence_complete, StopAuthority, StopEffect,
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

fn durable_stop_requires_every_runtime_coordinate(generation: u64, boot: &str, home: &str) {
    proof { reveal_strlit("boot"); reveal_strlit("home"); reveal_strlit(""); }
    let observed = stop_runtime_evidence_complete(generation, boot, home);
    let complete = stop_runtime_evidence_complete(1, "boot", "home");
    let no_generation = stop_runtime_evidence_complete(0, "boot", "home");
    let no_boot = stop_runtime_evidence_complete(1, "", "home");
    let no_home = stop_runtime_evidence_complete(1, "boot", "");
    assert(complete && !no_generation && !no_boot && !no_home && (observed ==> generation > 0 && boot@.len() > 0 && home@.len() > 0)); // checks stop_runtime_evidence_result with stop_settlement_client::durable_stop_requires_every_runtime_coordinate in stop_settlement::durable_stop_requires_generation_boot_and_home
}

}
