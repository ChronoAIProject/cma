verus! {
    pub open spec fn revive_agent_query_limit_rule(capacity: u32, limit: i64) -> bool {
        limit as int == capacity as int + 1
    }

    pub open spec fn revive_agent_slot_rule(captured: usize, capacity: u32, available: bool) -> bool {
        available == (captured as int + 1 <= capacity as int)
    }

    pub open spec fn paused_agent_lineage_rule(
        lineage: &PausedAgentLineage<'_>,
        sandbox_id: &str,
        owner: &str,
        accepted: bool,
    ) -> bool {
        accepted == ((lineage.sandbox_id@, lineage.owner@, lineage.status@)
            == (sandbox_id@, owner@, "paused"@))
    }
}
