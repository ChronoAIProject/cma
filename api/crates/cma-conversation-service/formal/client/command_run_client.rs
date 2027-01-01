use cma_conversation_service::agent_command_worker::run_rules::{
    claim_proof, dispatched_pause, found_command, funding_due, funding_pause, owner_needed, owner_step, preparable, prompt_waits,
    readiness_report, reconcile_again, revival_proof, run_step, scanned_stop, unseen_pause, FundingAnswer, OwnerState, OwnerStep,
    Proof, ProofUse, Readiness, ReadinessReport, ReconcileEnd, RunStep,
};
use cma_conversation_service::agent_command_worker::pacing_rules::{Actor, Sender, Source};
use cma_conversation_service::agent_command_worker::waiting_rules::{Waiting, WorkKind, WorkLease, WorkState};
use vstd::prelude::*;

verus! {
    pub fn waiting(kind: WorkKind, lease: WorkLease, deadline: Option<u64>) -> (work: Waiting)
        ensures work == (Waiting { kind, state: WorkState::Queued, dispatched: false, lease, deadline }),
    {
        Waiting { kind, state: WorkState::Queued, dispatched: false, lease, deadline }
    }

    pub fn only_the_asked_command_is_driven(asked: &str) {
        let same = found_command(asked, asked);
        proof { reveal_strlit("acmd_1"); reveal_strlit("acmd_2"); assert("acmd_1"@[5] != "acmd_2"@[5]); }
        let other = found_command("acmd_1", "acmd_2");
        assert(same && !other); // checks found_command_rule with command_run_client::only_the_asked_command_is_driven in command_worker_rules::only_the_asked_command_is_driven
    }

    pub fn a_scanned_row_serves_one_open_stop() {
        let stop = waiting(WorkKind::Interrupt, WorkLease::Free, Some(100));
        let open = scanned_stop(stop, Some(99));
        let ended = scanned_stop(stop, Some(100));
        let leased = scanned_stop(waiting(WorkKind::Interrupt, WorkLease::Until(Some(99)), Some(100)), Some(98));
        let followup = scanned_stop(waiting(WorkKind::Followup, WorkLease::Free, Some(100)), Some(99));
        assert(open && !ended && !leased && !followup); // checks scanned_stop_rule with command_run_client::a_scanned_row_serves_one_open_stop in command_worker_rules::a_scanned_row_serves_one_open_stop
    }

    pub fn each_run_takes_one_step(kind: WorkKind) {
        let open = waiting(kind, WorkLease::Free, Some(100));
        let ended = run_step(Waiting { state: WorkState::Ended, dispatched: true, ..open }, Some(60), Some(50));
        let bound = run_step(Waiting { dispatched: true, ..open }, Some(60), Some(50));
        let early = run_step(open, Some(60), Some(50));
        let due = run_step(open, Some(50), Some(50));
        let too_late = run_step(open, Some(200), Some(100));
        let leased = run_step(waiting(kind, WorkLease::Until(Some(51)), Some(100)), None, Some(50));
        assert(ended is Ended && bound is Reconcile && early == RunStep::Pause(10) && due is Open && too_late is Open && leased is Idle); // checks run_step_rule with command_run_client::each_run_takes_one_step in command_worker_rules::each_run_takes_one_step
    }

    pub fn only_a_waiting_person_asks_the_owner_first(lease: WorkLease) {
        let followup = waiting(WorkKind::Followup, lease, Some(100));
        let other = waiting(WorkKind::Other, lease, Some(100));
        let without = owner_step(followup, Some(50), None);
        let steady = owner_step(followup, Some(50), Some(OwnerState { ready: true, busy: false }));
        let busy = owner_step(followup, Some(50), Some(OwnerState { ready: true, busy: true }));
        let starting = owner_step(followup, Some(50), Some(OwnerState { ready: false, busy: false }));
        let late = owner_step(followup, Some(100), Some(OwnerState { ready: false, busy: false }));
        let schedule = owner_step(other, Some(50), Some(OwnerState { ready: false, busy: false }));
        assert(without is Open && steady is AskLocal && busy is Defer && starting is Defer && late is Open && schedule is Open); // checks owner_step_rule with command_run_client::only_a_waiting_person_asks_the_owner_first in command_worker_rules::only_a_waiting_person_asks_the_owner_first
    }

    pub fn a_prompt_needs_time_of_its_owner(actor: Actor, source: Source, message: bool) {
        let message_sender = Sender { actor, source, message };
        let short = prompt_waits(message_sender, Some(false));
        let enough = prompt_waits(message_sender, Some(true));
        let alone = prompt_waits(message_sender, None);
        assert(short == message && !enough && !alone); // checks prompt_waits_rule with command_run_client::a_prompt_needs_time_of_its_owner in command_worker_rules::a_prompt_needs_time_of_its_owner
    }

    pub fn a_revival_proof_runs_nothing(same_command: bool) {
        let absent = claim_proof(Proof::Absent);
        let execute = claim_proof(Proof::Execute);
        let revive = claim_proof(Proof::Revive { same_command });
        assert(absent is Without && execute is Use && revive is Refuse); // checks claim_proof_rule with command_run_client::a_revival_proof_runs_nothing in command_worker_rules::a_revival_proof_runs_nothing
    }

    pub fn a_revival_needs_the_proof_of_its_command() {
        let absent = revival_proof(Proof::Absent);
        let execute = revival_proof(Proof::Execute);
        let own = revival_proof(Proof::Revive { same_command: true });
        let foreign = revival_proof(Proof::Revive { same_command: false });
        assert(absent is Without && execute is Refuse && own is Use && foreign is Refuse); // checks revival_proof_rule with command_run_client::a_revival_needs_the_proof_of_its_command in command_worker_rules::a_revival_needs_the_proof_of_its_command
    }

    pub fn only_open_work_is_prepared(kind: WorkKind) {
        let open = preparable(waiting(kind, WorkLease::Until(Some(50)), Some(100)), Some(99));
        let late = preparable(waiting(kind, WorkLease::Free, Some(100)), Some(100));
        let leased = preparable(waiting(kind, WorkLease::Until(Some(50)), Some(100)), Some(49));
        assert(open && !late && !leased); // checks preparable_rule with command_run_client::only_open_work_is_prepared in command_worker_rules::only_open_work_is_prepared
    }

    pub fn a_slow_or_refused_check_is_reported() {
        let quick = readiness_report(WorkKind::Interrupt, 99, Readiness::Ready);
        let slow = readiness_report(WorkKind::Interrupt, 100, Readiness::Ready);
        let waits = readiness_report(WorkKind::Interrupt, 0, Readiness::ActiveTurn);
        let turn = readiness_report(WorkKind::Followup, 5000, Readiness::ActiveTurn);
        let refused = readiness_report(WorkKind::Other, 0, Readiness::Other);
        assert(quick is Nothing && slow is Stop && waits is Stop && turn is Nothing && refused is NotReady); // checks readiness_report_rule with command_run_client::a_slow_or_refused_check_is_reported in command_worker_rules::a_slow_or_refused_check_is_reported
    }

    pub fn open_money_is_looked_at_again(pause: u128) {
        let refused = funding_pause(FundingAnswer::Refused, pause);
        let late = funding_pause(FundingAnswer::Late, pause);
        let settled = funding_pause(FundingAnswer::Settled, pause);
        assert(refused == pause && late == pause && settled == 0); // checks funding_pause_rule with command_run_client::open_money_is_looked_at_again in command_worker_rules::open_money_is_looked_at_again
    }

    pub fn an_unseen_command_may_still_hold_money(pause: u128) {
        let funded = unseen_pause(true, pause);
        let unfunded = unseen_pause(false, pause);
        assert(funded == pause && unfunded == 0); // checks unseen_pause_rule with command_run_client::an_unseen_command_may_still_hold_money in command_worker_rules::an_unseen_command_may_still_hold_money
    }

    pub fn money_is_settled_after_a_dispatch_or_an_end(kind: WorkKind, lease: WorkLease) {
        let open = waiting(kind, lease, Some(100));
        let queued = funding_due(open);
        let bound = funding_due(Waiting { dispatched: true, ..open });
        let ended = funding_due(Waiting { state: WorkState::Ended, ..open });
        assert(!queued && bound && ended); // checks funding_due_rule with command_run_client::money_is_settled_after_a_dispatch_or_an_end in command_worker_rules::money_is_settled_after_a_dispatch_or_an_end
    }

    pub fn only_agent_writes_need_the_owner(owned: bool) {
        let agent = owner_needed(owned, true);
        let ledger = owner_needed(owned, false);
        assert(agent == owned && !ledger); // checks owner_needed_rule with command_run_client::only_agent_writes_need_the_owner in command_worker_rules::only_agent_writes_need_the_owner
    }

    pub fn only_a_stale_continuation_is_repeated(owned: bool) {
        let continued = reconcile_again(ReconcileEnd::StaleClaim, owned, true);
        let ordinary = reconcile_again(ReconcileEnd::StaleClaim, owned, false);
        let refused = reconcile_again(ReconcileEnd::Refused, owned, true);
        let done = reconcile_again(ReconcileEnd::Done, owned, true);
        assert(continued == owned && !ordinary && !refused && !done); // checks reconcile_again_rule with command_run_client::only_a_stale_continuation_is_repeated in command_worker_rules::only_a_stale_continuation_is_repeated
    }

    pub fn ended_work_is_not_checked_again(configured: u128) {
        let queued = dispatched_pause(WorkState::Queued, configured);
        let running = dispatched_pause(WorkState::Running, configured);
        let ended = dispatched_pause(WorkState::Ended, configured);
        assert(queued == configured && running == configured && ended == 0); // checks dispatched_pause_rule with command_run_client::ended_work_is_not_checked_again in command_worker_rules::ended_work_is_not_checked_again
    }
}
