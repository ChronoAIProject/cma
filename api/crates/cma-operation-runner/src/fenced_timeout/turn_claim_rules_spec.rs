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

pub open spec fn turn_queue_entry_result(facts: TurnQueueFacts, row: ((u8, u64), TurnQueueRow)) -> bool {
    let available = facts.queued && !facts.dispatched && !facts.live_lease;
    let previous = facts.agent matches Some(agent) && agent.restart_order matches Some(order)
        && facts.order <= order;
    let held = (facts.queued && !facts.live_lease && !facts.dispatched && !facts.expired && facts.deferred)
        || (facts.message && !facts.dispatched && facts.waiting_channel);
    let ready = match facts.agent {
        None => available,
        Some(agent) => {
            let refuse_only = !agent.live || agent.stopping || facts.expired;
            let ordinary = !facts.deferred && !agent.operation_blocks;
            let permitted = !facts.message || (agent.ready && !agent.active_turn
                && agent.first_message_allows && !agent.timeout_blocks
                && agent.prior_messages_delivered && (facts.onboarding ==> agent.work_settled));
            available && !previous && (refuse_only || (ordinary && permitted))
        }
    };
    &&& row.0 == (if facts.replacement { 0u8 } else { 1u8 }, facts.order)
    &&& row.1.before_restart == previous
    &&& row.1.message == facts.message
    &&& row.1.holds_messages == held
    &&& row.1.ready == ready
}

pub open spec fn turn_lane_result(facts: TurnLaneFacts<'_>, action: TurnLaneAction<'_>) -> bool {
    let valid = facts.valid_holder && (facts.now matches Some(start)
        && facts.expires_at matches Some(end) && 0 < end as int - start as int <= 60);
    let order = facts.order <= facts.last_order;
    let fence_fits = facts.next_fence < i64::MAX as u64;
    let command = facts.queued && !facts.dispatched && facts.same_agent
        && !facts.command_live && facts.next_fence != 0 && (facts.expired || !facts.deferred);
    if !valid {
        action is Invalid
    } else if !order {
        action is Corrupt
    } else if facts.lane_live {
        action is Busy
    } else if !fence_fits {
        action is Corrupt
    } else if !command {
        action is Conflict
    } else if facts.revision == u64::MAX {
        action is Corrupt
    } else {
        action matches TurnLaneAction::Write {
            agent, command, holder, expiry, fence, following_fence, revision,
        } && agent == facts.agent && command == facts.command && holder == facts.holder
            && expiry == facts.expiry && fence == facts.next_fence
            && following_fence == facts.next_fence + 1 && revision == facts.revision + 1
    }
}
}
