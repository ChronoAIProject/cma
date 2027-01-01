use cma_sandbox_contract::assigned_home::assigned_sandbox_name;
use cma_runtime_wire::agent_sandbox::model::dns_label_rule;
use vstd::prelude::*;

verus! {

pub fn check_assigned_sandbox(name: &str) {
    let absent = assigned_sandbox_name(None);
    let assigned = assigned_sandbox_name(Some(name));
    let ghost valid = dns_label_rule(vstd::utf8::encode_utf8(name@));
    let ghost exact = absent is None && (valid ==> assigned == Some(name)) && (!valid ==> assigned is None);
    assert(exact); // checks assigned_sandbox_rule with assigned_home_client::check_assigned_sandbox in home_volume::only_a_named_sandbox_is_assigned
}

}
