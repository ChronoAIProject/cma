use super::waiting_rules::{claimable_rule, queue_ended_rule};

verus! {
    pub open spec fn found_command_rule(asked: &str, found: &str, same: bool) -> bool {
        same <==> asked@ == found@
    }

    pub open spec fn scanned_stop_rule(work: Waiting, now: Option<u64>, usable: bool) -> bool {
        usable <==> work.kind is Interrupt && claimable_rule(work, now, true) && queue_ended_rule(work.deadline, now, false)
    }

    pub open spec fn run_step_rule(work: Waiting, retry_after: Option<u64>, now: Option<u64>, step: RunStep) -> bool {
        let undecided = !(work.state is Ended) && !work.dispatched;
        let early = retry_after is Some && now is Some && now->Some_0 < retry_after->Some_0 && queue_ended_rule(work.deadline, now, false);
        match step {
            RunStep::Ended => work.state is Ended,
            RunStep::Reconcile => !(work.state is Ended) && work.dispatched,
            RunStep::Pause(seconds) => undecided && early && seconds == retry_after->Some_0 - now->Some_0,
            RunStep::Idle => undecided && !early && claimable_rule(work, now, false),
            RunStep::Open => undecided && !early && claimable_rule(work, now, true),
        }
    }

    pub open spec fn owner_step_rule(work: Waiting, now: Option<u64>, owner: Option<OwnerState>, step: OwnerStep) -> bool {
        let looks = owner is Some && !(work.kind is Other) && queue_ended_rule(work.deadline, now, false);
        let available = owner->Some_0.ready && !owner->Some_0.busy;
        match step {
            OwnerStep::Open => !looks,
            OwnerStep::AskLocal => looks && available,
            OwnerStep::Defer => looks && !available,
        }
    }

    pub open spec fn prompt_waits_rule(sender: Sender, can_start: Option<bool>, waits: bool) -> bool {
        waits <==> sender.message && can_start == Some(false)
    }

    pub open spec fn claim_proof_rule(held: Proof, used: ProofUse) -> bool {
        match used {
            ProofUse::Without => held is Absent,
            ProofUse::Use => held is Execute,
            ProofUse::Refuse => held is Revive,
        }
    }

    pub open spec fn revival_proof_rule(held: Proof, used: ProofUse) -> bool {
        match used {
            ProofUse::Without => held is Absent,
            ProofUse::Use => held == (Proof::Revive { same_command: true }),
            ProofUse::Refuse => held is Execute || held == (Proof::Revive { same_command: false }),
        }
    }

    pub open spec fn preparable_rule(work: Waiting, now: Option<u64>, open: bool) -> bool {
        open <==> queue_ended_rule(work.deadline, now, false) && claimable_rule(work, now, true)
    }

    pub open spec fn readiness_report_rule(kind: WorkKind, elapsed_ms: u128, readiness: Readiness, report: ReadinessReport) -> bool {
        match report {
            ReadinessReport::Stop => kind is Interrupt && (100 <= elapsed_ms || !(readiness is Ready)),
            ReadinessReport::NotReady => !(kind is Interrupt) && readiness is Other,
            ReadinessReport::Nothing => if kind is Interrupt { readiness is Ready && elapsed_ms < 100 } else { !(readiness is Other) },
        }
    }

    pub open spec fn unseen_pause_rule(funded: bool, pause: u128, wait: u128) -> bool {
        wait == (if funded { pause as int } else { 0 })
    }

    pub open spec fn funding_pause_rule(answer: FundingAnswer, pause: u128, wait: u128) -> bool {
        wait == (if answer is Settled { 0 } else { pause as int })
    }

    pub open spec fn funding_due_rule(work: Waiting, due: bool) -> bool {
        due <==> work.state is Ended || work.dispatched
    }

    pub open spec fn owner_needed_rule(owned: bool, writes_agent: bool, needed: bool) -> bool {
        needed <==> owned && writes_agent
    }

    pub open spec fn reconcile_again_rule(end: ReconcileEnd, owned: bool, continued: bool, again: bool) -> bool {
        again <==> end is StaleClaim && owned && continued
    }

    pub open spec fn dispatched_pause_rule(state: WorkState, configured: u128, wait: u128) -> bool {
        wait == (if state is Ended { 0 } else { configured as int })
    }
}
