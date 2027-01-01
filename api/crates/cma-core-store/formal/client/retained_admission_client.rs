use cma_core_store::sandbox_transactions::retained_admission_rules::{
    pause_runtime_agrees, agent_is_quiet, following_generation, interruption_position, number_after, parking_step,
    pausable_generation, pause_accepts_agent, pause_accepts_cohort, pause_waits_for_quiet, revive_takes_followup,
    saved_generation, stored_pause_cause, update_parks_agent,
    pause_reason, quiet_pause_step, update_parking_kind, RetainedPauseCause,
    AgentActivity, ParkedEntry, ParkingStep, PauseReason, SavedGeneration,
};
use cma_core_store::work_schema::envelope::rules::StoredGeneration;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {
    pub fn only_an_automatic_pause_waits() {
        let idle = pause_waits_for_quiet(PauseReason::Inactivity);
        let limit = pause_waits_for_quiet(PauseReason::SpendStop);
        let asked = pause_waits_for_quiet(PauseReason::Manual);
        let funding = pause_waits_for_quiet(PauseReason::PrepaidFunding);
        let credit = pause_waits_for_quiet(PauseReason::CreditStop);
        assert(idle && limit && !asked && !funding && !credit); // checks quiet_pause_rule with retained_admission_client::only_an_automatic_pause_waits in retained_admission::only_an_automatic_pause_waits
    }

    pub fn each_open_duty_ends_the_quiet(turn: u64, reason: u8) {
        let quiet = agent_is_quiet(&AgentActivity { active_turn: None::<u64>, settled: true, stop_reason: None::<u8>, queued: 0 });
        let turning = agent_is_quiet(&AgentActivity { active_turn: Some(turn), settled: true, stop_reason: None::<u8>, queued: 0 });
        let working = agent_is_quiet(&AgentActivity { active_turn: None::<u64>, settled: false, stop_reason: None::<u8>, queued: 0 });
        let stopping = agent_is_quiet(&AgentActivity { active_turn: None::<u64>, settled: true, stop_reason: Some(reason), queued: 0 });
        let waiting = agent_is_quiet(&AgentActivity { active_turn: None::<u64>, settled: true, stop_reason: None::<u8>, queued: 1 });
        assert(quiet && !turning && !working && !stopping && !waiting); // checks quiet_activity_rule with retained_admission_client::each_open_duty_ends_the_quiet in retained_admission::each_open_duty_ends_the_quiet
    }

    pub fn a_waiting_pause_accepts_only_quiet_agents() {
        let quiet = AgentActivity { active_turn: None::<u64>, settled: true, stop_reason: None::<u8>, queued: 0 };
        let working = AgentActivity { active_turn: None::<u64>, settled: false, stop_reason: None::<u8>, queued: 0 };
        let ready = pause_accepts_agent(AgentStatus::Ready, &quiet);
        let paused = pause_accepts_agent(AgentStatus::Paused, &quiet);
        let starting = pause_accepts_agent(AgentStatus::Starting, &quiet);
        let busy = pause_accepts_agent(AgentStatus::Ready, &working);
        assert(ready && paused && !starting && !busy); // checks quiet_participant_rule with retained_admission_client::a_waiting_pause_accepts_only_quiet_agents in retained_admission::a_waiting_pause_accepts_only_quiet_agents
    }

    pub fn every_agent_must_be_quiet() {
        let quiet = AgentActivity { active_turn: None::<u64>, settled: true, stop_reason: None::<u8>, queued: 0 };
        let ready = (AgentStatus::Ready, quiet);
        let paused = (AgentStatus::Paused, quiet);
        let busy = (AgentStatus::Ready, AgentActivity { queued: 1, ..quiet });
        let empty = pause_accepts_cohort::<u64, u8>(&[]);
        let both = pause_accepts_cohort(&[ready, paused]);
        let first = pause_accepts_cohort(&[busy, paused]);
        let last = pause_accepts_cohort(&[ready, busy]);
        let middle = pause_accepts_cohort(&[ready, busy, paused]);
        assert(empty && both && !first && !middle && !last); // checks quiet_cohort_rule with retained_admission_client::every_agent_must_be_quiet in retained_admission::only_a_waiting_pause_asks_for_quiet_agents
    }

    pub fn a_starting_agent_keeps_its_own_admission(turn: u64) {
        let working = parking_step(AgentStatus::Working, Some(turn), None::<u64>);
        let starting = parking_step(AgentStatus::Starting, None::<u64>, None::<u64>);
        let paused = parking_step(AgentStatus::Paused, None::<u64>, None::<u64>);
        let turning = parking_step(AgentStatus::Starting, Some(turn), None::<u64>);
        let timed = parking_step(AgentStatus::Paused, None::<u64>, Some(turn));
        assert(working is Park && starting is Keep && paused is Keep && turning is Refuse && timed is Refuse); // checks parking_step_rule with retained_admission_client::a_starting_agent_keeps_its_own_admission in retained_admission::a_starting_agent_keeps_its_own_admission
    }

    pub fn an_update_parks_only_its_own_ready_agents(own: (&str, &str), another: (&str, &str), timeout: u64)
        requires own.0@ != another.0@, own.1@ != another.1@,
    {
        let quiet = AgentActivity { active_turn: None::<u64>, settled: true, stop_reason: None::<u8>, queued: 0 };
        let working = AgentActivity { active_turn: None::<u64>, settled: false, stop_reason: None::<u8>, queued: 0 };
        let parked = update_parks_agent(own, own, AgentStatus::Ready, &quiet, None::<u64>);
        let sandbox = update_parks_agent((another.0, own.1), own, AgentStatus::Ready, &quiet, None::<u64>);
        let owner = update_parks_agent((own.0, another.1), own, AgentStatus::Ready, &quiet, None::<u64>);
        let paused = update_parks_agent(own, own, AgentStatus::Paused, &quiet, None::<u64>);
        let busy = update_parks_agent(own, own, AgentStatus::Ready, &working, None::<u64>);
        let timed = update_parks_agent(own, own, AgentStatus::Ready, &quiet, Some(timeout));
        assert(parked && !sandbox && !owner && !paused && !busy && !timed); // checks update_agent_parking_rule with retained_admission_client::an_update_parks_only_its_own_ready_agents in retained_admission::an_update_parks_only_its_own_ready_agents
    }

    pub fn a_stored_generation_names_the_running_runtime() {
        proof { reveal_strlit("image"); reveal_strlit(""); }
        let unnamed = pause_runtime_agrees("", StoredGeneration::Integer(7), 7);
        let absent = pause_runtime_agrees("image", StoredGeneration::Absent, 7);
        let null = pause_runtime_agrees("image", StoredGeneration::Null, 7);
        let same = pause_runtime_agrees("image", StoredGeneration::Integer(7), 7);
        let other = pause_runtime_agrees("image", StoredGeneration::Integer(6), 7);
        let text = pause_runtime_agrees("image", StoredGeneration::Other, 7);
        assert(!unnamed && absent && null && same && !other && !text); // checks admitted_generation_rule with retained_admission_client::a_stored_generation_names_the_running_runtime in retained_admission::a_stored_generation_names_the_running_runtime
    }

    pub fn a_damaged_generation_is_named() {
        let absent = saved_generation(StoredGeneration::Absent);
        let first = saved_generation(StoredGeneration::Integer(0));
        let used = saved_generation(StoredGeneration::Integer(7));
        let negative = saved_generation(StoredGeneration::Integer(-1));
        let text = saved_generation(StoredGeneration::Other);
        assert(absent == SavedGeneration::Used(0) && first == SavedGeneration::Used(0) && used == SavedGeneration::Used(7) && negative is Negative && text is Invalid); // checks saved_generation_rule with retained_admission_client::a_damaged_generation_is_named in retained_admission::a_damaged_generation_is_named
    }

    pub fn only_a_requested_revive_takes_an_update(image: &str, next: &str)
        requires image@ != next@,
    {
        let alone = revive_takes_followup(None, image, false);
        let taken = revive_takes_followup(Some(next), image, true);
        let automatic = revive_takes_followup(Some(next), image, false);
        let same = revive_takes_followup(Some(image), image, true);
        assert(alone && taken && !automatic && !same); // checks followup_revive_rule with retained_admission_client::only_a_requested_revive_takes_an_update in retained_admission::only_a_requested_revive_takes_an_update
    }

    pub fn only_a_provisioned_runtime_is_paused() {
        let first = pausable_generation(Some(1));
        let zero = pausable_generation(Some(0));
        let none = pausable_generation(None);
        assert(first == Some(1u64) && zero is None && none is None); // checks pausable_generation_rule with retained_admission_client::only_a_provisioned_runtime_is_paused in retained_admission::only_a_provisioned_runtime_is_paused
    }

    pub fn the_next_generation_follows_both_records() {
        let row = following_generation(7, 3);
        let sandbox = following_generation(3, 7);
        let last = following_generation(0, u64::MAX);
        assert(row == Some(8u64) && sandbox == Some(8u64) && last is None); // checks following_generation_rule with retained_admission_client::the_next_generation_follows_both_records in retained_admission::the_next_generation_follows_both_records
    }

    pub fn a_number_never_wraps() {
        let same = number_after(7, 0);
        let third = number_after(7, 3);
        let last = number_after(u64::MAX, 1);
        assert(same == Some(7u64) && third == Some(10u64) && last is None); // checks number_after_rule with retained_admission_client::a_number_never_wraps in retained_admission::a_number_never_wraps
    }

    pub fn the_first_interruption_ends_the_turn() {
        let later: [ParkedEntry; 4] = [ParkedEntry::Other, ParkedEntry::TurnInterrupted, ParkedEntry::TurnInterrupted, ParkedEntry::Other];
        let quiet: [ParkedEntry; 2] = [ParkedEntry::Other, ParkedEntry::Other];
        let found = interruption_position(&later);
        let missing = interruption_position(&quiet);
        assert(later@[0] is Other && later@[1] is TurnInterrupted && later@[2] is TurnInterrupted && later@[3] is Other);
        assert(quiet@[0] is Other && quiet@[1] is Other);
        assert(found == Some(1usize) && missing is None); // checks interruption_position_rule with retained_admission_client::the_first_interruption_ends_the_turn in retained_admission::the_first_interruption_ends_the_turn
    }

    pub fn each_cause_keeps_its_stored_text() {
        let asked = stored_pause_cause(PauseReason::Manual);
        let funding = stored_pause_cause(PauseReason::PrepaidFunding);
        let idle = stored_pause_cause(PauseReason::Inactivity);
        let limit = stored_pause_cause(PauseReason::SpendStop);
        let credit = stored_pause_cause(PauseReason::CreditStop);
        assert(asked@ == "manual"@ && funding@ == "prepaid_funding"@ && idle@ == "inactivity"@ && limit@ == "spend_stop"@ && credit@ == "credit_stop"@); // checks stored_pause_cause_rule with retained_admission_client::each_cause_keeps_its_stored_text in retained_admission::each_cause_keeps_its_stored_text
    }

    pub fn each_retained_pause_keeps_its_reason(when: &str, evidence: u8) {
        let manual = pause_reason(&RetainedPauseCause::<u8>::Manual);
        let prepaid = pause_reason(&RetainedPauseCause::<u8>::PrepaidFunding);
        let idle = pause_reason(&RetainedPauseCause::<u8>::Inactivity { eligible_at: when });
        let spend = pause_reason(&RetainedPauseCause::<u8>::SpendStop);
        let credit = pause_reason(&RetainedPauseCause::CreditStop(evidence));
        assert(manual is Manual && prepaid is PrepaidFunding && idle is Inactivity && spend is SpendStop && credit is CreditStop); // checks retained_pause_reason_rule with retained_admission_client::each_retained_pause_keeps_its_reason in retained_admission::each_retained_pause_keeps_its_reason
    }

    pub fn only_a_waiting_pause_asks_for_quiet_agents() {
        let idle = quiet_pause_step(PauseReason::Inactivity, None);
        let spend = quiet_pause_step(PauseReason::SpendStop, None);
        let cohort = [
            (AgentStatus::Ready, AgentActivity { active_turn: None::<u64>, settled: true, stop_reason: None::<u8>, queued: 0 }),
            (AgentStatus::Ready, AgentActivity { active_turn: None::<u64>, settled: true, stop_reason: None::<u8>, queued: 1 }),
            (AgentStatus::Paused, AgentActivity { active_turn: None::<u64>, settled: true, stop_reason: None::<u8>, queued: 0 }),
        ];
        let accepted = pause_accepts_cohort(&cohort);
        assert(!accepted);
        let busy = quiet_pause_step(PauseReason::SpendStop, Some(accepted));
        let quiet = quiet_pause_step(PauseReason::Inactivity, Some(true));
        let manual = quiet_pause_step(PauseReason::Manual, None);
        let funding = quiet_pause_step(PauseReason::PrepaidFunding, None);
        let credit = quiet_pause_step(PauseReason::CreditStop, None);
        let bypass = quiet_pause_step(PauseReason::Manual, Some(accepted));
        assert(idle is Check && spend is Check && busy is Refuse && quiet is Accept && manual is Accept && funding is Accept && credit is Accept && bypass is Accept); // checks quiet_pause_step_rule with retained_admission_client::only_a_waiting_pause_asks_for_quiet_agents in retained_admission::only_a_waiting_pause_asks_for_quiet_agents
    }

    pub fn another_operation_parks_no_agent() {
        let update = update_parking_kind(MajorOpKind::UpdateSandboxImage);
        let pause = update_parking_kind(MajorOpKind::PauseSandbox);
        let revive = update_parking_kind(MajorOpKind::ReviveSandbox);
        assert(update && !pause && !revive); // checks update_parking_kind_rule with retained_admission_client::another_operation_parks_no_agent in retained_admission::another_operation_parks_no_agent
    }
}
