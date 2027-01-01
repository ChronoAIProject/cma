use cma_sandbox_ops::agent_worker::capacity_reconnect_rules::{
    capacity_reconnect_visit, ReconnectAction,
};
use vstd::prelude::*;

verus! {

pub fn check_capacity_reconnect_visit_rule() {
    let matched = capacity_reconnect_visit(ReconnectAction::Ordinary { expected_revision: 7 }, 7);
    let displaced = capacity_reconnect_visit(ReconnectAction::Ordinary { expected_revision: 8 }, 7);
    let recovered = capacity_reconnect_visit(ReconnectAction::Recovered, 7);
    let deferred = capacity_reconnect_visit(ReconnectAction::Deferred, 7);
    let ghost exact = matched is Attach && displaced is Deferred
        && recovered is Scheduled && deferred is Deferred;
    assert(exact); // checks capacity_reconnect_visit_rule with check_capacity_reconnect_visit_rule in retained_connection::capacity_reconnect_binds_the_candidate_revision
}

}
