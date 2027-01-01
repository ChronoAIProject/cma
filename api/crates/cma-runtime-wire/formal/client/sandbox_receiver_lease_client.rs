use cma_runtime_wire::owner_protocol::{sandbox_receiver_offer, SandboxReceiverLease};

verus! {

pub fn check_sandbox_receiver_offer(opted_in: bool, advertised_ms: u64) {
    let accepted = sandbox_receiver_offer(opted_in, advertised_ms);
    let ghost expected = match (opted_in, advertised_ms) {
        (_, 1_000) => Some(SandboxReceiverLease::Standard),
        (true, 3_000) => Some(SandboxReceiverLease::Startup),
        _ => None,
    };
    assert(accepted == expected); // checks sandbox_receiver_offer_rule with check_sandbox_receiver_offer in sandbox_receiver_lease::mixed_versions_keep_the_standard_offer_and_opt_in_is_required
}

pub fn check_sandbox_receiver_duration(lease: SandboxReceiverLease) {
    let millis = lease.millis();
    assert(millis == if lease == SandboxReceiverLease::Startup { 3_000u64 } else { 1_000u64 }); // checks sandbox_receiver_lease_ms with check_sandbox_receiver_duration in sandbox_receiver_lease::mixed_versions_keep_the_standard_offer_and_opt_in_is_required
}

}
