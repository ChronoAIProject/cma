use cma_sandbox_ops::lifecycle_worker_discovery_rules::{discovery_recovery_required, DiscoveryWake};
use vstd::prelude::*;

verus! {

pub fn check_discovery_recovery_required_rule() {
    let member = discovery_recovery_required(DiscoveryWake::Membership);
    let timer = discovery_recovery_required(DiscoveryWake::Timer);
    let submission = discovery_recovery_required(DiscoveryWake::Submission);
    assert(member && !timer && !submission); // checks discovery_recovery_required_rule with check_discovery_recovery_required_rule in lifecycle_readiness::worker_discovery_keeps_membership_and_pending_scan_order
}

}
