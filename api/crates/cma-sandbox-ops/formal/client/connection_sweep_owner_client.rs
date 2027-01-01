use cma_sandbox_ops::agent_worker::connection_sweep_owner_rules::{
    connection_sweep_owner_matches, ConnectionSweepOwner,
};
use vstd::prelude::*;

verus! {

pub fn check_connection_sweep_owner_rule() {
    let target = ConnectionSweepOwner {
        placement: Some(("agent", "sandbox")), member: "member", protocol: 4,
    };
    let wrong_protocol = ConnectionSweepOwner {
        placement: Some(("agent", "sandbox")), member: "member", protocol: 5,
    };
    let wrong_sandbox = ConnectionSweepOwner {
        placement: Some(("agent", "other")), member: "member", protocol: 4,
    };
    let wrong_agent = ConnectionSweepOwner {
        placement: Some(("other", "sandbox")), member: "member", protocol: 4,
    };
    let wrong_member = ConnectionSweepOwner {
        placement: Some(("agent", "sandbox")), member: "other", protocol: 4,
    };
    let missing = ConnectionSweepOwner { placement: None, member: "member", protocol: 4 };
    let expected = ("agent", "sandbox", "member", 4);
    let exact = connection_sweep_owner_matches(target, expected);
    let protocol = connection_sweep_owner_matches(wrong_protocol, expected);
    let sandbox = connection_sweep_owner_matches(wrong_sandbox, expected);
    let agent = connection_sweep_owner_matches(wrong_agent, expected);
    let member = connection_sweep_owner_matches(wrong_member, expected);
    let absent = connection_sweep_owner_matches(missing, expected);
    assert(exact && !protocol && !sandbox && !agent && !member && !absent); // checks connection_sweep_owner_rule with check_connection_sweep_owner_rule in retained_connection::connection_sweep_requires_exact_acquired_placement_and_scope
}

}
