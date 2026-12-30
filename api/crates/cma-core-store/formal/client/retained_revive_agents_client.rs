use cma_core_store::retained_revive_agents::rules::{
    paused_agent_lineage_matches, revive_agent_query_limit, revive_agent_slot_available,
    PausedAgentLineage,
};
use vstd::prelude::*;

verus! {
    pub fn check_revive_agent_query_limit(capacity: u32) {
        let limit = revive_agent_query_limit(capacity);
        let full = revive_agent_query_limit(256);
        let empty = revive_agent_query_limit(0);
        assert(limit as int > capacity as int && limit as int <= capacity as int + 1 && full == 257 && empty == 1); // checks revive_agent_query_limit_rule as retained_revive_agent_limit with retained_revive_agents_client::check_revive_agent_query_limit in retained_revive_agents::paused_revive_agent_boundary_keeps_limit_and_lineage
    }

    pub fn check_revive_agent_slot(captured: usize, capacity: u32) {
        let available = revive_agent_slot_available(captured, capacity);
        let last = revive_agent_slot_available(255, 256);
        let full = revive_agent_slot_available(256, 256);
        let empty = revive_agent_slot_available(0, 0);
        assert((available ==> (captured as int) < capacity as int) && last && !full && !empty); // checks revive_agent_slot_rule as retained_revive_agent_slot with retained_revive_agents_client::check_revive_agent_slot in retained_revive_agents::paused_revive_agent_boundary_keeps_limit_and_lineage
    }

    pub fn check_paused_agent_lineage(lineage: &PausedAgentLineage<'_>, sandbox_id: &str, owner: &str) {
        proof {
            reveal_strlit("sandbox");
            reveal_strlit("owner");
            reveal_strlit("paused");
            reveal_strlit("ready");
            reveal_strlit("other");
        }
        let exact = PausedAgentLineage { sandbox_id: "sandbox", owner: "owner", status: "paused" };
        let ready = PausedAgentLineage { sandbox_id: "sandbox", owner: "owner", status: "ready" };
        let foreign = PausedAgentLineage { sandbox_id: "sandbox", owner: "other", status: "paused" };
        let accepted = paused_agent_lineage_matches(lineage, sandbox_id, owner);
        let matches = paused_agent_lineage_matches(&exact, "sandbox", "owner");
        let wrong_status = paused_agent_lineage_matches(&ready, "sandbox", "owner");
        let wrong_owner = paused_agent_lineage_matches(&foreign, "sandbox", "owner");
        assert((accepted ==> lineage.sandbox_id@ == sandbox_id@ && lineage.owner@ == owner@ && lineage.status@ == "paused"@) && matches && !wrong_status && !wrong_owner); // checks paused_agent_lineage_rule as retained_revive_agent_lineage with retained_revive_agents_client::check_paused_agent_lineage in retained_revive_agents::paused_revive_agent_boundary_keeps_limit_and_lineage
    }
}
