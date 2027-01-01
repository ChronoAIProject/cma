use super::waiting_rules::queue_ended_rule;

verus! {
    pub open spec fn lease_end_rule(work: Waiting, requested: Option<u64>, proposed: Option<u64>, end: LeaseEnd) -> bool {
        let stop = work.kind is Interrupt;
        let ended = queue_ended_rule(work.deadline, requested, true);
        let capped = queue_ended_rule(work.deadline, proposed, true);
        match end {
            LeaseEnd::QueueEnded => stop && ended,
            LeaseEnd::AtDeadline => stop && !ended && capped,
            LeaseEnd::Full => !stop || (!ended && !capped),
        }
    }

    pub open spec fn planned_stop_rule(kind: WorkKind, expires_at: &str, deadline: &str, authorized: bool, planned: bool) -> bool {
        planned <==> kind is Interrupt && expires_at@ == deadline@ && authorized
    }

    pub open spec fn claim_matches_rule(observed: ClaimView<'_>, claimed: ClaimView<'_>, same_receipt: bool, dispatched: bool, exact: bool) -> bool {
        exact <==> {
            &&& claimed.holder@ == observed.holder@
            &&& claimed.agent@ == observed.agent@
            &&& claimed.key@ == observed.key@
            &&& claimed.target_turn == observed.target_turn
            &&& claimed.revision as int == observed.revision as int + 1
            &&& same_receipt
            &&& !dispatched
        }
    }

    pub open spec fn ended_stop_recovery_rule(kind: WorkKind, sandbox: &str, agent: &str, last: LastOperation, asks: bool) -> bool {
        asks <==> kind is Followup && sandbox@ == "active"@ && agent@ == "ready"@ && last == (LastOperation::Stop { blocks: true })
    }

    pub open spec fn lane_wait_rule(last: LastOperation, timeout_blocks: bool, undelivered: bool, wait: LaneWait) -> bool {
        let held = last == (LastOperation::Stop { blocks: true }) || last == (LastOperation::Other { blocks: true });
        match wait {
            LaneWait::Operation => held,
            LaneWait::Timeout => !held && timeout_blocks,
            LaneWait::Message => !held && !timeout_blocks && undelivered,
            LaneWait::Lane => !held && !timeout_blocks && !undelivered,
        }
    }

    pub open spec fn late_stop_rule(work: Waiting, recheck_at: Option<u64>, late: bool) -> bool {
        late <==> work.kind is Interrupt && queue_ended_rule(work.deadline, recheck_at, true)
    }
}
