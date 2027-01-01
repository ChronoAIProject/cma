use vstd::prelude::*;

use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease};
use cma_sandbox_ops::agent_worker::control_custody_rules::{live_control_lease, AgentControlWatch};

verus! {

pub fn check_live_control_lease_rule(original: &ActiveOpLease) {
    let kept = live_control_lease(original, AgentControlWatch::Untracked);
    let withdrawn = live_control_lease(original, AgentControlWatch::Tracked(None));
    let same = live_control_lease(original, AgentControlWatch::Tracked(Some(original)));
    let ghost facts = lease_facts(original);
    let ghost expected = ((&kept) matches Some(lease) && lease_facts(lease) == facts)
        && withdrawn.is_none()
        && ((&same) matches Some(lease) && lease_facts(lease) == facts);
    assert(expected); // checks live_control_lease_rule with check_live_control_lease_rule in control_custody::agent_control_watch_keeps_original_custody_and_expiry
}

pub fn check_replacement_control_lease(original: &ActiveOpLease, observed: &ActiveOpLease) {
    let admitted = live_control_lease(original, AgentControlWatch::Tracked(Some(observed)));
    let ghost old = lease_facts(original);
    let ghost new = lease_facts(observed);
    assert((new.2 != old.2 || new.3 != old.3 || new.5 < old.5) ==> admitted.is_none());
    assert((&admitted) matches Some(lease) ==> lease_facts(lease) == new);
}

}
