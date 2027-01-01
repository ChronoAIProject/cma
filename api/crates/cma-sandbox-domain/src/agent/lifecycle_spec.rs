use crate::status::agent_live;

verus! {

pub open spec fn stop_request_rule(
    status: AgentStatus, requested: Option<&AgentStopReason>, recorded: Option<&AgentStopReason>,
    result: Result<(), SandboxModelError>,
) -> bool {
    result == if agent_live(status, true) && requested is None && recorded is None {
        Ok::<(), SandboxModelError>(())
    } else {
        Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "agent.requested_stop_reason" })
    }
}

pub open spec fn stopped_skill_rule(
    status: AgentStatus, last: Option<AgentSkillInstallStatus>, fails: bool,
) -> bool {
    fails <==> status is Stopping && last is Some && last->0 is Pending
}

pub open spec fn ended_turn_rule(active: Option<u64>, settlement: TurnSettlement) -> bool {
    settlement.active is None && settlement.ended == active
}

pub open spec fn open_effect_at(
    receipts: Seq<AgentWorkReceipt>, debts: Seq<AgentCleanupDebt>, index: int,
) -> bool {
    if 0 <= index < receipts.len() {
        receipts[index].effect is OpenConversation
    } else {
        receipts.len() <= index < receipts.len() + debts.len()
            && debts[index - receipts.len()].effect is OpenConversation
    }
}

pub open spec fn operation_at(
    receipts: Seq<AgentWorkReceipt>, debts: Seq<AgentCleanupDebt>, index: int,
) -> Seq<char> {
    if index < receipts.len() {
        receipts[index].operation_id@
    } else {
        debts[index - receipts.len()].operation_id@
    }
}

/// Among the first `end` entries, `found` is the one that opened the process.
pub open spec fn only_open_effect(
    receipts: Seq<AgentWorkReceipt>, debts: Seq<AgentCleanupDebt>, end: int, found: Option<&str>,
) -> bool {
    match found {
        None => forall |i: int| i < end ==> !#[trigger] open_effect_at(receipts, debts, i),
        Some(operation) => exists |only: int| {
            &&& only < end && #[trigger] open_effect_at(receipts, debts, only)
            &&& operation@ == operation_at(receipts, debts, only)
            &&& forall |i: int| i < end && #[trigger] open_effect_at(receipts, debts, i) ==> i == only
        },
    }
}

pub open spec fn open_process_rule(
    receipts: Seq<AgentWorkReceipt>, debts: Seq<AgentCleanupDebt>, result: Result<&str, SandboxModelError>,
) -> bool {
    let end = receipts.len() + debts.len();
    match result {
        Ok(operation) => only_open_effect(receipts, debts, end as int, Some(operation)),
        Err(refusal) => {
            &&& refusal == SandboxModelError::InvalidValue { field: "agent.work.open_process" }
            &&& only_open_effect(receipts, debts, end as int, None)
                || exists |a: int, b: int| a < b && #[trigger] open_effect_at(receipts, debts, a)
                    && #[trigger] open_effect_at(receipts, debts, b)
        },
    }
}

pub open spec fn unset_counter_rule(counter: u64, unset: bool) -> bool {
    unset <==> counter == 0
}

pub open spec fn unset_flag_rule(flag: bool, unset: bool) -> bool {
    unset <==> !flag
}

pub open spec fn idle_agent_rule(
    status: AgentStatus, settled: bool, stop: Option<&AgentStopReason>, active_turn: Option<u64>,
    queued: Seq<QueuedAgentMessage>, first_message: Option<FirstMessageDelivery>,
    operation: Option<AgentOperationDelivery>, idle: bool,
) -> bool {
    idle <==> {
        &&& status is Ready && settled && stop is None && active_turn is None
        &&& forall |i: int| 0 <= i < queued.len() ==> (#[trigger] queued[i]).state is Delivered
        &&& first_message is None || first_message->0 is Completed || first_message->0 is Failed
        &&& operation is None || !(operation->0 is DispatchFenced || operation->0 is RecoveryRequired)
    }
}

} // verus!
