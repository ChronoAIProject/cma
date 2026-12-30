verus! {
    pub open spec fn rollback_closure_needed_rule(restarting: bool, deleting: bool, result: bool) -> bool {
        !result <==> (!restarting || !deleting)
    }

    pub open spec fn rollback_closure_match_rule(closed: &str, stored: &str, result: bool) -> bool {
        result <==> closed@ == stored@
    }

    pub open spec fn rollback_agent_witness_rule(agent: AgentEvidence, witness: StopWitness, result: bool) -> bool {
        let stopped = (agent.stopped, agent.owner_stop, agent.pending_stop, agent.active_lease) == (true, true, false, false);
        let lineage = agent.stopped_at.is_some() && agent.conversation.is_some() && witness.workspace.is_some()
            && (agent.stopped_at.unwrap()@, agent.conversation.unwrap()@, agent.workspace@, agent.sandbox@, agent.slot@)
                == (witness.completed_at@, witness.conversation@, witness.workspace.unwrap()@, witness.sandbox@, witness.slot@);
        let runtime = witness.runtime_generation > 0 && witness.boot@.len() > 0 && witness.home@.len() > 0;
        let eligible = stopped && lineage && witness.time_valid && witness.conversation_nonblank && runtime && witness.processes == 0;
        if result { eligible } else { !eligible }
    }

    pub open spec fn rollback_authority_rule(lease: LeaseEvidence, e: RollbackEvidence, result: bool) -> bool {
        let qualified = lease.restart && lease.rollback && lease.operation@.len() > 0;
        let exact_operation = e.reserved_operation@ == lease.operation@ && e.settled_operation@ == lease.operation@;
        let exact_action = e.reserved_action@ == lease.action@ && e.response_action@ == lease.action@;
        let origin = lease.originating_fence > 0 && e.reserved_origin == lease.originating_fence
            && e.provenance_origin == lease.originating_fence && e.write_fence >= lease.originating_fence;
        let authority = lease.fence as int == e.write_fence as int + 1
            && (lease.current_fence, e.reserved_authority, e.response_authority, e.settled_fence)
                == (lease.fence, lease.fence, lease.fence, lease.fence);
        let eligible = qualified && exact_operation && exact_action && origin && authority
            && 0 < e.settled_revision <= lease.revision;
        if result { eligible } else { !eligible }
    }
}
