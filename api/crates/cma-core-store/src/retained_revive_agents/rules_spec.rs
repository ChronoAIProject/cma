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

    pub open spec fn retained_page_rule<I, E>(further: Option<Result<I, E>>, complete: Result<bool, E>) -> bool {
        match further {
            None => complete == Ok::<bool, E>(true),
            Some(Ok(_)) => complete == Ok::<bool, E>(false),
            Some(Err(error)) => complete == Err::<bool, E>(error),
        }
    }

    pub open spec fn roster_step_rule(pending: bool, rows: usize, page_size: u32, step: RosterStep) -> bool {
        &&& (step is Complete) == !pending
        &&& (step is Conflict) == (pending && (rows as int) < page_size as int)
    }

    pub open spec fn publication_effect_rule<A, L>(publication: AgentPublication<'_, A, L>, effect: &str) -> bool {
        match publication {
            AgentPublication::PauseAdmission => effect@ == "pause.park_agent"@,
            AgentPublication::PauseCancellation => effect@ == "pause.restore_agent"@,
            AgentPublication::UpdateAdmission => effect@ == "update.park_agent"@,
            AgentPublication::Revive(_, _, _) => effect@ == "revive.publish_agent"@,
            AgentPublication::UpdateTarget(_, _) => effect@ == "update.publish_target_agent"@,
            AgentPublication::UpdateRollback(_, _) => effect@ == "update.publish_rollback_agent"@,
        }
    }

    pub open spec fn publication_attachment_rule<A, L>(
        publication: AgentPublication<'_, A, L>, attachment: Option<Option<A>>,
    ) -> bool {
        match publication {
            AgentPublication::Revive(original, _, _) => attachment == Some(original),
            AgentPublication::UpdateTarget(original, _) => attachment == Some(original),
            AgentPublication::UpdateRollback(original, _) => attachment == Some(original),
            _ => attachment.is_none(),
        }
    }
}
