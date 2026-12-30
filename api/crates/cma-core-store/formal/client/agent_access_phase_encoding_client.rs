use cma_core_store::agent_access_requests::{
    phase_encoding::{phase_from_wire_index, phase_wire_index},
    AgentAccessPhase,
};
use vstd::prelude::*;

verus! {
    pub fn encode_preserves_updating_and_waiting_quiet() {
        let updating = phase_wire_index(AgentAccessPhase::Updating);
        assert(updating == 3); // checks phase_to_wire_rule with agent_access_phase_encoding_client::encode_preserves_updating_and_waiting_quiet in agent_access_requests::access_request_phases_keep_their_stored_tags_and_public_status
        let quiet = phase_wire_index(AgentAccessPhase::WaitingQuiet);
        assert(quiet == 2);
    }

    pub fn decode_preserves_waiting_quiet_and_updating() {
        let quiet = phase_from_wire_index(2);
        assert(quiet == Some(AgentAccessPhase::WaitingQuiet)); // checks phase_from_wire_rule with agent_access_phase_encoding_client::decode_preserves_waiting_quiet_and_updating in agent_access_requests::access_request_phases_keep_their_stored_tags_and_public_status
        let updating = phase_from_wire_index(3);
        assert(updating == Some(AgentAccessPhase::Updating));
        let invalid = phase_from_wire_index(11);
        assert(invalid.is_none());
    }
}
