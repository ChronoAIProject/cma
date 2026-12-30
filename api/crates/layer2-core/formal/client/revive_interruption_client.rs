mod revive_interruption_cases {
use cma_conversation_types::sandbox::agent_io::AgentResponseStatus;
use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::revive_interruption_rules::*;
use vstd::prelude::*;

verus! {
    fn control_successor(lease: &ActiveOpLease)
        requires
            lease_facts(lease).1 == MajorOpKind::DeleteAgent,
            lease_facts(lease).2 == 11,
            lease_facts(lease).7 == OpExecPhase::Executing,
            lease_facts(lease).0.len() > 0,
    {
        let stale = revive_interruption_control(11, Some(lease));
        assert(stale.is_none()); // checks revive_interruption_control_result with control_successor in revive_interruption::only_the_exact_successor_control_can_interrupt_a_wake
        let valid = revive_interruption_control(10, Some(lease));
        assert(valid == Some(lease));
    }

    fn exact_control_plan(previous: u64, lease: Option<&ActiveOpLease>) {
        let actual = revive_interruption_control(previous, lease);
        assert(actual.is_some() == (lease matches Some(current) && {
            let facts = lease_facts(current);
            (facts.1 == MajorOpKind::StopAgent || facts.1 == MajorOpKind::DeleteAgent)
            && facts.7 == OpExecPhase::Executing && facts.0.len() > 0 && facts.2 > previous
        }));
        assert(actual.is_some() ==> actual == lease);
    }

    fn exact_cutoff(item: WakeInterruptionCommand, cutoff: u64) {
        let known = WakeInterruptionCommand {
            status: AgentResponseStatus::Queued, revision: 7, cursor: 19,
            lease: false, dispatch: false, failure: false, observation: false,
        };
        let at_cutoff = revive_interruption_plan(known, 19);
        assert(at_cutoff == WakeInterruption::Cancel { revision: 8 }); // checks revive_interruption_plan_result with exact_cutoff in revive_interruption::only_covered_unexecuted_commands_advance_their_revision
        let beyond = revive_interruption_plan(known, 18);
        assert(beyond == WakeInterruption::Refuse);
        let advanced = revive_interruption_plan(item, cutoff);
        assert(match advanced {
            WakeInterruption::Cancel { revision } => revision as int == item.revision as int + 1
                && item.cursor <= cutoff && item.status == AgentResponseStatus::Queued
                && !item.lease && !item.dispatch && !item.failure && !item.observation,
            WakeInterruption::PreserveCancellation => item.status == AgentResponseStatus::Cancelled,
            _ => true,
        });
    }

    fn target_receipt(agent: &str, receipt: WakeInterruptionReceipt) {
        proof! { reveal_strlit("command"); reveal_strlit("another-command"); }
        let wrong_key = revive_interruption_receipt("agent", WakeInterruptionReceipt {
            map_key: "another-command", command: "command", agent: "agent",
        });
        assert(wrong_key == WakeReceiptSelection::ConflictingKey); // checks revive_interruption_receipt_result with target_receipt in revive_interruption::only_the_controlled_agents_exact_receipt_key_is_staged
        let exact = revive_interruption_receipt("agent", WakeInterruptionReceipt {
            map_key: "command", command: "command", agent: "agent",
        });
        assert(exact == WakeReceiptSelection::Stage);
        let chosen = revive_interruption_receipt(agent, receipt);
        assert((chosen == WakeReceiptSelection::Stage)
            == (agent@ == receipt.agent@ && receipt.map_key@ == receipt.command@));
        assert((chosen == WakeReceiptSelection::Ignore) == (agent@ != receipt.agent@));
    }

    fn whole_receipt_set(agent: &str, receipts: &[WakeInterruptionReceipt]) {
        proof! { reveal_strlit("other-agent"); reveal_strlit("agent"); reveal_strlit("key"); reveal_strlit("wrong-key"); }
        let exact = WakeInterruptionReceipt { map_key: "key", command: "key", agent: "agent" };
        let foreign = WakeInterruptionReceipt { map_key: "wrong-key", command: "key", agent: "other-agent" };
        let bad = WakeInterruptionReceipt { map_key: "wrong-key", command: "key", agent: "agent" };
        let ordered = [foreign, exact, exact];
        let selected = revive_interruption_set("agent", &ordered);
        assert(selected matches Ok(plan) && plan@ == seq![false, true, true]); // checks revive_interruption_set_result with whole_receipt_set in revive_interruption::every_parked_candidate_is_selected_or_the_first_bad_key_is_returned
        let malformed = [foreign, exact, bad, exact];
        let refused = revive_interruption_set("agent", &malformed);
        assert(refused == Err(2usize));
        let result = revive_interruption_set(agent, receipts);
        assert(match result {
            Ok(plan) => plan@.len() == receipts@.len()
                && (forall |i: int| 0 <= i < receipts@.len() ==>
                    (#[trigger] plan@[i]) == (agent@ == receipts@[i].agent@)),
            Err(index) => index < receipts@.len() && agent@ == receipts@[index as int].agent@
                && receipts@[index as int].map_key@ != receipts@[index as int].command@,
        });
    }
}
}
