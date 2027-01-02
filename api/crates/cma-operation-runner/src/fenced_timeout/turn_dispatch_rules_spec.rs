use super::turn_rules::{turn_approval_wait_result, turn_bind_gate_result, turn_bind_result, turn_log_result};

verus! {
pub open spec fn turn_external_approval_wait_result(
    open: bool, rows: Option<&[ApprovalWait]>, waiting: bool,
) -> bool {
    match rows {
        Some(rows) => turn_approval_wait_result(open, rows, waiting),
        None => !waiting,
    }
}

pub open spec fn turn_latest_started_result(entries: Seq<Option<u64>>, latest: Option<u64>) -> bool {
    match latest {
        None => forall |i: int| 0 <= i < entries.len() ==> (#[trigger] entries[i]) is None,
        Some(turn) => exists |i: int| 0 <= i < entries.len() && #[trigger] entries[i] == Some(turn)
            && (forall |j: int| i < j < entries.len() ==> (#[trigger] entries[j]) is None),
    }
}

pub open spec fn turn_personal_policy_result<E>(owner: Option<Result<bool, E>>, step: PersonalPolicy<E>) -> bool {
    &&& (step is ReadCommand <==> owner == Some(Ok(true)))
    &&& (step is Conflict <==> owner is None || owner == Some(Ok(false)))
    &&& (owner matches Some(Err(error)) ==> step == PersonalPolicy::Corrupt(error))
}

pub open spec fn turn_dispatch_claim_result(
    authority: &[u8], execution: bool, claimed: bool, step: BindGateStep,
) -> bool {
    let required = authority.starts_with(b"binding:") || authority.starts_with(b"guild-launch:");
    turn_bind_gate_result(BindGate::Claim { needs_execution: required, execution, claimed }, step)
}

pub open spec fn turn_first_permission_result(
    terminal: Option<bool>, trigger: bool, bound: Option<bool>, step: FirstPermission,
) -> bool {
    let pending = terminal matches Some(done) && !done;
    let confirmed = bound matches Some(owned) && owned;
    let rejected = bound matches Some(owned) && !owned;
    &&& (step is Admit <==> !pending || trigger && confirmed)
    &&& (step is VerifyTrigger <==> pending && trigger && bound is None)
    &&& (step is Refuse <==> pending && (!trigger || rejected))
}

pub open spec fn turn_dispatch_action_result<I, M, A>(
    command: DispatchCommand<'_, I, M, A>, proposed: ProposedBind<'_>, action: DispatchAction<'_, I, M, A>,
) -> bool {
    match command {
        DispatchCommand::Message(input, order, metadata) => {
            let after = match order {
                DispatchOrder::AfterTurn(turn) => turn,
                _ => None,
            };
            action == DispatchAction::Message(input, after, metadata)
        }
        _ => match action {
            DispatchAction::Refuse(reason) => reason != BindDecision::Bind && turn_bind_result(proposed, reason),
            _ => turn_bind_result(proposed, BindDecision::Bind) && match command {
                DispatchCommand::Steer(input) => action == DispatchAction::Steer(input),
                DispatchCommand::Interrupt => action is Interrupt,
                DispatchCommand::Answer(id, decision) => action == DispatchAction::Answer(id, decision),
                DispatchCommand::Message(..) => action is Message,
            },
        },
    }
}

pub open spec fn recorded_answer(entry: Option<BindLog<'_>>) -> bool {
    entry matches Some(log) && log is Answer && turn_log_result(log, true)
}

pub open spec fn has_recorded_answer(rows: Seq<Option<BindLog<'_>>>) -> bool {
    exists |i: int| 0 <= i < rows.len() && #[trigger] recorded_answer(rows[i])
}

pub open spec fn turn_dispatch_log_result(check: DispatchLog<'_>, found: bool) -> bool {
    match check {
        DispatchLog::Fence(entry) =>
            found <==> (entry matches Some(log) && log is Fence && turn_log_result(log, true)),
        DispatchLog::Start(entry) =>
            found <==> (entry matches Some(log) && log is Start && turn_log_result(log, true)),
        DispatchLog::Answer(rows) =>
            found == has_recorded_answer(rows@),
    }
}

pub open spec fn turn_dispatch_task_result<T, I>(
    previous: &T, accepted: Option<&I>, step: DispatchTask<'_, T, I>,
) -> bool {
    &&& (step == DispatchTask::Keep(previous) <==> accepted is None)
    &&& (accepted matches Some(intent) ==> step == DispatchTask::Bind(intent))
}

pub open spec fn turn_dispatch_pending_result(entries: Seq<DispatchDelivery>, blocked: bool) -> bool {
    blocked <==> exists |i: int| 0 <= i < entries.len() && !((#[trigger] entries[i]) is Delivered)
}

pub open spec fn dispatch_record_prefix<T>(rows: Seq<Option<T>>, end: int) -> Seq<T>
    decreases end,
{
    if end <= 0 {
        Seq::empty()
    } else {
        let previous = dispatch_record_prefix(rows, end - 1);
        match rows[end - 1] {
            Some(value) => previous.push(value),
            None => previous,
        }
    }
}

pub open spec fn turn_dispatch_records_result<T>(entries: Seq<Option<T>>, selected: Seq<T>) -> bool {
    selected == dispatch_record_prefix(entries, entries.len() as int)
}
}
