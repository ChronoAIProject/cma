use cma_sandbox_domain::agent_observations::agent_observations_empty;
use vstd::prelude::*;

verus! {

fn check_agent_observations_empty(present: &u8) {
    let empty = agent_observations_empty::<u8, u8, u8, u8, u8>(None, None, None, false, None, None);
    let directory = agent_observations_empty::<u8, u8, u8, u8, u8>(Some(present), None, None, false, None, None);
    let description = agent_observations_empty::<u8, u8, u8, u8, u8>(None, Some(present), None, false, None, None);
    let source = agent_observations_empty::<u8, u8, u8, u8, u8>(None, None, Some(present), false, None, None);
    let preview = agent_observations_empty::<u8, u8, u8, u8, u8>(None, None, None, true, None, None);
    let usage = agent_observations_empty::<u8, u8, u8, u8, u8>(None, None, None, false, Some(present), None);
    let task = agent_observations_empty::<u8, u8, u8, u8, u8>(None, None, None, false, None, Some(present));
    assert(empty && !directory && !description && !source && !preview && !usage && !task); // checks agent_observations_empty_result with agent_observations_client::check_agent_observations_empty in agent_observations_cases::every_persisted_observation_slot_prevents_default
}

}
