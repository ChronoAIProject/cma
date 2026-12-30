use cma_core_store::restart_rollback_stop::rules::*;
use vstd::prelude::*;

verus! {
    fn transition(restarting: bool, deleting: bool) {
        let carry = closure_needed(true, true);
        assert(carry); // checks rollback_closure_needed_rule with restart_rollback_stop_client::transition in restart_rollback_stop::only_restart_delete_carries_the_exact_stop_time
        let other = closure_needed(false, true);
        assert(!other);
        let actual = closure_needed(restarting, deleting);
        assert(actual <==> restarting && deleting);
    }

    fn completion(closed: &str, stored: &str) {
        proof! { reveal_strlit("one"); reveal_strlit("two"); }
        let same = closure_matches("one", "one");
        assert(same); // checks rollback_closure_match_rule with restart_rollback_stop_client::completion in restart_rollback_stop::only_restart_delete_carries_the_exact_stop_time
        let other = closure_matches("one", "two");
        assert(!other);
        let result = closure_matches(closed, stored);
        assert(result <==> closed@ == stored@);
    }

    fn agent(agent: AgentEvidence, witness: StopWitness) {
        proof! { reveal_strlit("boot"); reveal_strlit("home"); }
        let expected = AgentEvidence {
            stopped: true, owner_stop: true, pending_stop: false, active_lease: false,
            stopped_at: Some("time"), conversation: Some("conv"), workspace: "workspace",
            sandbox: "sandbox", slot: "slot",
        };
        let observed = StopWitness {
            completed_at: "time", time_valid: true, conversation: "conv", conversation_nonblank: true,
            workspace: Some("workspace"), sandbox: "sandbox", slot: "slot", runtime_generation: 1,
            boot: "boot", home: "home", processes: 0,
        };
        let accepted = valid_agent_witness(expected, observed);
        assert(accepted);
        let refused = valid_agent_witness(expected, StopWitness {processes: 1, ..observed});
        assert(!refused); // checks rollback_agent_witness_rule with restart_rollback_stop_client::agent in restart_rollback_stop::stop_receipt_requires_exact_agent_lineage_and_no_processes
        if valid_agent_witness(agent, witness) {
            assert(agent.owner_stop && !agent.pending_stop && !agent.active_lease && witness.processes == 0);
            assert(witness.slot@ == agent.slot@ && witness.sandbox@ == agent.sandbox@);
        }
    }

    fn fences(lease: LeaseEvidence, evidence: RollbackEvidence) {
        proof! { reveal_strlit("op"); }
        let expected = LeaseEvidence {
            restart: true, rollback: true, operation: "op", current_fence: 4, fence: 4,
            originating_fence: 2, action: "action", revision: 10,
        };
        let observed = RollbackEvidence {
            reserved_operation: "op", reserved_origin: 2, write_fence: 3, reserved_authority: 4,
            reserved_action: "action", settled_operation: "op", settled_fence: 4, settled_revision: 9,
            response_authority: 4, response_action: "action", provenance_origin: 2,
        };
        let accepted = valid_rollback_fence(expected, observed);
        assert(accepted);
        let stale = valid_rollback_fence(expected, RollbackEvidence {response_authority: 3, ..observed});
        assert(!stale); // checks rollback_authority_rule with restart_rollback_stop_client::fences in restart_rollback_stop::rollback_authority_is_the_exact_successor_of_the_written_fence
        if valid_rollback_fence(lease, evidence) {
            assert(evidence.write_fence as int + 1 == lease.fence as int);
            assert(evidence.response_authority == lease.current_fence && evidence.provenance_origin == lease.originating_fence);
            assert(0 < evidence.settled_revision <= lease.revision);
        }
    }
}
