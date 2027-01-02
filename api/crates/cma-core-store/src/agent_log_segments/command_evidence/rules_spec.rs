verus! {

#[verifier::prophetic]
pub open spec fn command_evidence_source_answers_once<
    'a, A, E, F: Fn(&'a A, &'a A) -> bool, G: FnOnce() -> Result<SourceFormat, E>,
>(
    stored: &'a A, agent: &'a A, equal: F, format: G,
) -> bool {
    &&& crate::rules::answers_one_result_for(equal, stored, agent)
    &&& (equal.ensures((stored, agent), true) ==> crate::rules::answers_one_result(format))
}

#[verifier::prophetic]
pub open spec fn command_evidence_source_rule<
    'a, A, E, F: Fn(&'a A, &'a A) -> bool, G: FnOnce() -> Result<SourceFormat, E>,
>(stored: &'a A, agent: &'a A, equal: F, format: G, read: Result<SourceRead, E>) -> bool {
    match read {
        Ok(SourceRead::Refused) => equal.ensures((stored, agent), false),
        Ok(SourceRead::Legacy) => equal.ensures((stored, agent), true) && format.ensures((), Ok(SourceFormat::Legacy)),
        Ok(SourceRead::Certified) => equal.ensures((stored, agent), true) && format.ensures((), Ok(SourceFormat::Segmented)),
        Err(error) => equal.ensures((stored, agent), true) && format.ensures((), Err(error)),
    }
}

pub open spec fn command_evidence_dispatch_rule(link: DispatchLink<'_>, linked: bool) -> bool {
    linked == match link {
        DispatchLink::Agent(dispatched, head) => dispatched@ == head@,
        DispatchLink::Operation(dispatched, recorded) => dispatched == recorded,
    }
}

#[verifier::prophetic]
pub open spec fn command_turn_agrees<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    current: TurnRecord<'a, T>, stored: TurnRecord<'a, T>, equal: F, agrees: bool,
) -> bool {
    equal.ensures((current.facts, stored.facts), agrees)
}

#[verifier::prophetic]
pub open spec fn command_evidence_turn_answers_once<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    turn: u64, stored: TurnRecord<'a, T>, ended: bool, active: Option<TurnRecord<'a, T>>, completed: Option<TurnRecord<'a, T>>, equal: F,
) -> bool {
    stored.turn == turn ==> {
        &&& match active {
            Some(record) if !ended || record.turn == turn =>
                crate::rules::answers_one_result_for(equal, record.facts, stored.facts),
            _ => true,
        }
        &&& match completed {
            Some(record) if record.turn == turn =>
                crate::rules::answers_one_result_for(equal, record.facts, stored.facts),
            _ => true,
        }
    }
}

#[verifier::prophetic]
pub open spec fn command_evidence_turn_rule<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    turn: u64, stored: TurnRecord<'a, T>, ended: bool, active: Option<TurnRecord<'a, T>>,
    completed: Option<TurnRecord<'a, T>>, equal: F, current: bool,
) -> bool {
    if current {
        &&& stored.turn == turn
        &&& !ended ==> active is Some
        &&& active matches Some(record) ==>
                (record.turn == turn || !ended ==> command_turn_agrees(record, stored, equal, true))
        &&& completed matches Some(record) ==>
                (record.turn == turn ==> command_turn_agrees(record, stored, equal, true))
    } else {
        ||| stored.turn != turn
        ||| !ended && active is None
        ||| active matches Some(record) && (record.turn == turn || !ended)
                && command_turn_agrees(record, stored, equal, false)
        ||| completed matches Some(record) && record.turn == turn
                && command_turn_agrees(record, stored, equal, false)
    }
}

pub open spec fn command_evidence_prewrite_rule(message: bool, failure: Option<u64>, point: Option<u64>) -> bool {
    point == if message { failure } else { None }
}

pub open spec fn command_evidence_approval_scope_rule(
    message: bool, end: Option<u64>, turn: u64, generation: u64, state: ApprovalState, scope: ApprovalScope,
) -> bool {
    let open = message && end is None;
    let gone = !state.live || state.runtime != Some(generation);
    &&& (scope is Unneeded) == !open
    &&& (scope is Pending) == (open && state.epoch == turn)
    &&& (scope is Closed) == (open && state.epoch > turn && gone)
    &&& scope matches ApprovalScope::Closed(at) ==> at == state.epoch
}

pub open spec fn command_evidence_approval_fact_rule(
    turn: u64, key: &str, fact: ApprovalFact<'_>, request: Option<u64>,
) -> bool {
    request == if fact.epoch == turn && fact.turn == Some(turn) && fact.id@ == key@ { fact.request } else { None }
}

pub open spec fn command_evidence_approval_row_rule(
    pending: Option<&str>, requested: Option<&str>, proved: bool,
) -> bool {
    proved == (pending matches Some(id) ==> (requested matches Some(row) && row@ == id@))
}

pub open spec fn command_evidence_point_rule(sequence: u64, first_active: i64, last: i64, source: PointSource) -> bool {
    &&& (source is Refused) == !(1 <= sequence <= last)
    &&& (source is Sealed) == (1 <= sequence <= last && sequence < first_active)
}

pub open spec fn command_evidence_budget_rule(retained: usize, size: usize, limit: usize, total: Option<usize>) -> bool {
    &&& (total is Some) == (retained + size <= limit)
    &&& total matches Some(total) ==> total == retained + size
}

pub open spec fn command_evidence_requested_rule(requested: Seq<u64>, sequence: u64, asked: bool) -> bool {
    asked == requested.contains(sequence)
}

pub open spec fn command_evidence_retention_rule<R>(
    retained: usize, size: usize, limit: usize, previous: Option<&R>, retention: PointRetention,
) -> bool {
    match retention {
        PointRetention::OverBudget => retained + size > limit,
        PointRetention::Duplicate => retained + size <= limit && previous is Some,
        PointRetention::Keep(total) => retained + size <= limit && previous is None && total == retained + size,
    }
}

pub open spec fn command_evidence_complete_rule(found: Seq<u64>, requested: Seq<u64>, complete: bool) -> bool {
    complete == (found == requested)
}

pub open spec fn command_evidence_audit_mode_rule(commands: usize, mode: AuditMode) -> bool {
    (mode is Single) == (commands == 1)
}

pub open spec fn command_evidence_audit_rule(mode: AuditMode, failure: EvidenceFailure, outcome: AuditOutcome) -> bool {
    &&& (outcome is Stop) == (failure is Driver && mode is Shared)
    &&& (outcome is Corrupt) == (failure is Missing || failure is Contradiction)
}

pub open spec fn command_evidence_tail_rule<S, R>(tail: &SharedTail<S, R>, read: TailRead<&S, &R>) -> bool {
    match tail {
        SharedTail::Pending(selected) => read == TailRead::<&S, &R>::Collect(selected),
        SharedTail::Verified(rows) => read == TailRead::<&S, &R>::Reuse(rows),
        SharedTail::OverBudget => read is Alone,
    }
}

pub open spec fn command_evidence_share_rule<S, R, E>(visited: Result<(), E>, kept: Option<R>, shared: Result<SharedTail<S, R>, E>) -> bool {
    match shared {
        Err(error) => visited == Err::<(), E>(error),
        Ok(SharedTail::Verified(rows)) => visited is Ok && kept == Some(rows),
        Ok(SharedTail::OverBudget) => visited is Ok && kept is None,
        Ok(SharedTail::Pending(_)) => false,
    }
}

}
