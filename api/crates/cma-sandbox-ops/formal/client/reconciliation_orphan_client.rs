use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_ops::sandbox::reconciliation_orphan_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_orphan_handle_matches_rule(handle: &[u8]) {
    let same = orphan_handle_matches(handle, handle);
    assert(same); // checks orphan_handle_matches_rule with reconciliation_orphan_client::check_orphan_handle_matches_rule in reconciliation_orphan_runtime::retained_runtime_edges_match_durable_authority
    let prefix = orphan_handle_matches(b"runtime-longer", b"runtime");
    assert(!prefix);
}

pub fn check_retain_orphan_runtime_rule() {
    let authority = OrphanRuntimeAuthority {
        status: SandboxStatus::Paused,
        current: None,
        suspended_handle: None,
        high_water: 7,
        has_provision: false,
        has_live_operation: false,
        has_checkpoint: false,
        home_released: Some(false),
    };
    let equal_non_native = retain_orphan_runtime(&authority, b"remote:old", 7);
    assert(!equal_non_native); // checks retain_orphan_runtime_rule with reconciliation_orphan_client::check_retain_orphan_runtime_rule in reconciliation_orphan_runtime::retained_runtime_edges_match_durable_authority
    let owned_native = retain_orphan_runtime(&authority, b"agent-sandbox:old", 6);
    assert(owned_native);
    let future = retain_orphan_runtime(&authority, b"remote:future", 8);
    assert(future);
    let checkpoint = retain_orphan_runtime(
        &OrphanRuntimeAuthority { has_checkpoint: true, ..authority },
        b"remote:captured",
        7,
    );
    assert(checkpoint);
}

}
