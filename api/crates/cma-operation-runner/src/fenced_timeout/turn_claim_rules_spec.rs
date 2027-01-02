verus! {

pub open spec fn turn_messages_held(queue: &[TurnQueueRow], last: int) -> bool {
    exists |j: int| 0 <= j < last && !(#[trigger] queue@[j]).before_restart && queue@[j].holds_messages
}

pub open spec fn turn_row_eligible(queue: &[TurnQueueRow], index: int) -> bool {
    let row = queue@[index];
    !row.before_restart && row.ready && (!row.message || !turn_messages_held(queue, index + 1))
}

pub open spec fn turn_queue_result(queue: &[TurnQueueRow], row: Option<usize>) -> bool {
    match row {
        Some(i) => i < queue@.len() && turn_row_eligible(queue, i as int)
            && forall|j: int| 0 <= j < i ==> !#[trigger] turn_row_eligible(queue, j),
        None => forall|j: int| 0 <= j < queue@.len() ==> !#[trigger] turn_row_eligible(queue, j),
    }
}

pub open spec fn turn_interrupt_result<'a, T, E>(
    facts: InterruptObservation<'a>, lane: InterruptLane<'a, T, E>, step: InterruptStep<'a, T, E>,
) -> bool {
    let selected = facts.selected matches Some(row) && row.id@ == facts.observed.id@
        && row.revision == facts.observed.revision;
    let elapsed = facts.now matches Some(now) && facts.deadline matches Some(limit) && now >= limit;
    if !selected || !facts.same_record || !facts.interrupt || elapsed {
        step is Stale
    } else {
        match lane {
            InterruptLane::Untried => step == InterruptStep::Claim {
                agent: facts.agent, holder: facts.proposed.holder, deadline: facts.deadline_text,
            },
            InterruptLane::Busy => step is Stale,
            InterruptLane::Failed(error) => step == InterruptStep::Failed(error),
            InterruptLane::Claimed { actual, live, result } => {
                let exact = actual matches Some(held) && live
                    && held.agent@ == facts.proposed.agent@
                    && held.command@ == facts.proposed.command@
                    && held.holder@ == facts.proposed.holder@
                    && held.fence == facts.proposed.fence;
                if exact { step == InterruptStep::Granted(result) } else { step is Stale }
            }
        }
    }
}
}
