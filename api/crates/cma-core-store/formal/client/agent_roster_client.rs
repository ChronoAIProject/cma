use cma_core_store::{agent_admission::roster::rules::*, agent_admission_errors::rules::AdmissionError};
use cma_operation_runner::fenced_timeout::Confirmed;
use vstd::prelude::*;

verus! {

fn only_a_new_publication_admits_its_agents() {
    let applied = admits_roster(&Confirmed::Applied(()));
    let replayed = admits_roster(&Confirmed::Replayed(()));
    let stale = admits_roster(&Confirmed::StaleFence);
    let superseded = admits_roster(&Confirmed::Superseded);
    assert(applied && !replayed && !stale && !superseded); // checks agent_roster_parent_rule with agent_roster_client::only_a_new_publication_admits_its_agents in agent_roster::only_an_applied_publication_admits_its_agents
}

fn a_driver_error_is_no_refusal() {
    let refused = roster_refusal(AdmissionError::<u8, bool>::Domain(3), 7);
    let present = roster_refusal(AdmissionError::<u8, bool>::AgentDuplicate, 7);
    let failed = roster_refusal(AdmissionError::<u8, bool>::Driver(true), 7);
    assert(refused == Ok::<u8, bool>(3) && present == Ok::<u8, bool>(7) && failed == Err::<u8, bool>(true)); // checks agent_roster_refusal_rule with agent_roster_client::a_driver_error_is_no_refusal in agent_roster::a_refused_agent_is_no_failure_of_the_publication
}

}
