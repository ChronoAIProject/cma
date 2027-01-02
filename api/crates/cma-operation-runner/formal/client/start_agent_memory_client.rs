use cma_operation_runner::fenced_timeout::start_agent_memory::*;
use cma_operation_runner::fenced_timeout::start_agent_rules::{MemoryStartupCheckout, MemoryStartupLease};
use cma_sandbox_domain::lease::ActiveOpLease;
use vstd::prelude::*;

verus! {

pub fn check_memory_startup_claim_step(lease: &ActiveOpLease) {
    let checkout = MemoryStartupCheckout::Materialize { base: "base", revision: 17 };
    let written = memory_startup_claim_step(MemoryStartupClaimFacts {
        placed: true,
        agent: Some(Some(3u8)),
        receiver: Some(Some(Some(7u64))),
        due: Some(true),
        parents: Some(Some(5u8)),
        journal: Some(Some(9u8)),
        lease_choice: Some(MemoryStartupLease::Reacquire(lease)),
        built_lease: Some(Some(lease)),
        checkout: Some(checkout),
    });
    let missing = memory_startup_claim_step(MemoryStartupClaimFacts::<u8, u8, u8> {
        placed: true,
        agent: None,
        receiver: None,
        due: None,
        parents: None,
        journal: None,
        lease_choice: None,
        built_lease: None,
        checkout: None,
    });
    let refused = memory_startup_claim_step(MemoryStartupClaimFacts::<u8, u8, u8> {
        placed: true,
        agent: Some(None),
        receiver: None,
        due: None,
        parents: None,
        journal: None,
        lease_choice: None,
        built_lease: None,
        checkout: None,
    });
    assert(written == MemoryStartupClaimStep::Write(lease, checkout) && missing == MemoryStartupClaimStep::ReadAgent && refused == MemoryStartupClaimStep::Decline); // checks memory_startup_claim_step_result with start_agent_memory_client::check_memory_startup_claim_step in start_agent_memory::memory_startup_claim_selects_exact_write_only_after_the_lease_and_checkout
}

}
