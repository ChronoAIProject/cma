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

    pub open spec fn roster_workspace_rule(
        stored: (&str, &str),
        sandbox_id: &str,
        owner: &str,
        accepted: bool,
    ) -> bool {
        accepted == ((stored.0@, stored.1@) == (sandbox_id@, owner@))
    }

    pub open spec fn ready_agent_settlement_rule(
        current_status: &str,
        next_status: &str,
        lease: Option<&SettlementLease<'_>>,
        request: Option<&SettlementRequest<'_>>,
        result: ReadyAgentSettlement<'_>,
    ) -> bool {
        let needed = next_status@ == "ready"@ && request is Some;
        let authorized = match (lease, request) {
            (Some(child), Some(parent)) => {
                let child_identity = (child.operation.kind, child.operation.id@);
                let parent_identity = (parent.operation.kind, parent.operation.id@);
                current_status@ == "paused"@
                    && child.fence > 0
                    && (child_identity == parent_identity || match parent.predecessor {
                        Some(prior) => child_identity == (prior.kind, prior.id@),
                        None => false,
                    })
            }
            _ => false,
        };
        match result {
            ReadyAgentSettlement::Skip => !needed,
            ReadyAgentSettlement::Conflict => needed && !authorized,
            ReadyAgentSettlement::Record { operation_id, fence } =>
                needed && authorized
                    && operation_id@ == lease->0.operation.id@
                    && fence == lease->0.fence,
        }
    }
}
