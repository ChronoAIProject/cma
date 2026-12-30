#[cfg(verus_keep_ghost)]
use cma_sandbox_domain::lease::lease_facts;

verus! {
    pub open spec fn revive_interruption_control_result(
        previous_fence: u64, lease: Option<&ActiveOpLease>, result: Option<&ActiveOpLease>,
    ) -> bool {
        let eligible = lease matches Some(current) && {
            let facts = lease_facts(current);
            &&& (facts.1 == MajorOpKind::StopAgent || facts.1 == MajorOpKind::DeleteAgent)
            &&& facts.7 == OpExecPhase::Executing
            &&& facts.0.len() > 0
            &&& previous_fence < facts.2
        };
        if eligible { result == lease } else { result.is_none() }
    }

    pub open spec fn revive_interruption_plan_result(
        command: WakeInterruptionCommand, cutoff: u64, result: WakeInterruption,
    ) -> bool {
        let unexecuted = !command.lease && !command.dispatch && !command.failure && !command.observation;
        let within_cutoff = command.revision > 0 && command.cursor <= cutoff;
        let queued = command.status == AgentResponseStatus::Queued;
        let cancelled = command.status == AgentResponseStatus::Cancelled;
        match result {
            WakeInterruption::PreserveCancellation => unexecuted && cancelled,
            WakeInterruption::Refuse => !unexecuted || (!cancelled && (!queued || !within_cutoff)),
            WakeInterruption::RevisionOverflow => unexecuted && queued && within_cutoff
                && command.revision == u64::MAX,
            WakeInterruption::Cancel { revision } => unexecuted && queued && within_cutoff
                && revision as int == command.revision as int + 1,
        }
    }

    pub open spec fn revive_interruption_receipt_result(
        agent: &str, receipt: WakeInterruptionReceipt, result: WakeReceiptSelection,
    ) -> bool {
        let targets_agent = agent@ == receipt.agent@;
        let exact_key = receipt.map_key@ == receipt.command@;
        match result {
            WakeReceiptSelection::Ignore => !targets_agent,
            WakeReceiptSelection::ConflictingKey => targets_agent && !exact_key,
            WakeReceiptSelection::Stage => targets_agent && exact_key,
        }
    }

    pub open spec fn same_wake_agent(agent: &str, receipt: WakeInterruptionReceipt) -> bool {
        agent@ == receipt.agent@
    }

    pub open spec fn bad_wake_key(agent: &str, receipt: WakeInterruptionReceipt) -> bool {
        same_wake_agent(agent, receipt) && receipt.map_key@ != receipt.command@
    }

    pub open spec fn revive_interruption_set_result(
        agent: &str,
        receipts: &[WakeInterruptionReceipt],
        result: Result<Vec<bool>, usize>,
    ) -> bool {
        match result {
            Ok(plan) => plan@.len() == receipts@.len()
                && (forall |i: int| 0 <= i < plan@.len() ==>
                    !bad_wake_key(agent, #[trigger] receipts@[i])
                        && plan@[i] == same_wake_agent(agent, receipts@[i])),
            Err(index) => index < receipts@.len()
                && bad_wake_key(agent, receipts@[index as int])
                && (forall |i: int| 0 <= i < index ==> !bad_wake_key(agent, #[trigger] receipts@[i])),
        }
    }
}
