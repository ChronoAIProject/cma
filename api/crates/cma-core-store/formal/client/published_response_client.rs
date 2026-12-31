use cma_core_store::agent_commands::published_response::rules::candidate_key;
use vstd::prelude::*;

verus! {
    pub fn only_the_origin_under_the_publishing_agent_is_read(origin: Option<u64>, agent: &str) {
        let present = candidate_key(Some(91u64), "agent-17");
        let missing = candidate_key(None::<u64>, "agent-17");
        let observed = candidate_key(origin, agent);
        let ghost literal_key = match &present {
            Some(key) => key.origin == 91 && key.agent@ == "agent-17"@,
            None => false,
        };
        let ghost exact_key = match &observed {
            Some(key) => origin == Some(key.origin) && key.agent@ == agent@,
            None => origin.is_none(),
        };
        assert(literal_key && missing.is_none() && exact_key); // checks published_response_candidate with published_response_client::only_the_origin_under_the_publishing_agent_is_read in published_response::the_exact_origin_and_agent_form_the_command_key
    }
}
