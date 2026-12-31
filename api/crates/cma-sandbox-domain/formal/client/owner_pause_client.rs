use cma_sandbox_domain::owner_pause::interrupt_reservation::{
    credit_interrupt_reservation_step, credit_interrupt_source_count, credit_interrupt_source_matches,
    CreditInterruptAttempt, CreditInterruptReservationStep, CreditInterruptSourceCount,
};
use cma_sandbox_domain::owner_pause::episode_receipts::{
    credit_episode_evidence, credit_episode_expectations_complete,
    credit_episode_expectations_distinct, credit_episode_receipt_route,
    CreditEpisodeEvidence, CreditEpisodeReceipt, CreditEpisodeReceiptRoute,
};
use cma_sandbox_domain::owner_pause::{
    credit_active_turns, credit_interrupt_retryable, credit_interrupt_target_matches, credit_pause_agent_ready,
    credit_drain_step, credit_pause_cause, credit_pause_episode_matches, credit_pause_target_matches, revive_may_write,
    CreditDrainState, CreditDrainStep, CreditInterruptCoordinates, CreditInterruptProgress, CreditInterruptRejection, CreditInterruptSnapshot, CreditPauseCoordinates,
    CreditPauseSnapshot, OwnerPauseCause,
};
use cma_sandbox_domain::owner_pause::source_terminal::{
    credit_source_custody_matches, credit_source_dispatch_matches, CreditSourceCustody,
};

use cma_sandbox_domain::{status::{AgentStatus, SandboxStatus}, OpExecPhase};
use cma_sandbox_domain::owner_pause::{
    credit_cohort_has_birth, credit_dispatch_route, credit_dispatch_write_accepted, credit_pause_cohort,
    CreditDispatchRoute, CreditPauseAgentBirth, CreditPauseCohort, CreditPauseCohortMember,
};
use vstd::prelude::*;

verus! {

fn check_credit_interrupt_attempt(current: Option<CreditInterruptAttempt<u64, u64>>) {
    let step = credit_interrupt_reservation_step(current);
    let ghost exact = match current {
        None => step matches CreditInterruptReservationStep::Reserve { attempt: 0, source: None },
        Some(previous) if previous.completed =>
            step matches CreditInterruptReservationStep::Replay(receipt) && receipt == previous.receipt,
        Some(previous) if !previous.undispatched_refusal => step is Pending,
        Some(previous) => {
            if previous.attempt >= 9_223_372_036_854_775_807u64 {
                step is AttemptExhausted
            } else {
                step matches CreditInterruptReservationStep::Reserve { attempt: next, source: Some(bound) }
                    && next > previous.attempt && next - previous.attempt == 1 && bound == previous.source
            }
        }
    };
    assert(exact); // checks credit_interrupt_attempt_rule with owner_pause_client::check_credit_interrupt_attempt in owner_pause::credit_interrupt_advances_only_a_qualified_attempt
}

fn check_credit_interrupt_source_count(count: usize) {
    let result = credit_interrupt_source_count(count);
    let ghost expected = if count == 0 { CreditInterruptSourceCount::Missing }
        else if count == 1 { CreditInterruptSourceCount::Single }
        else { CreditInterruptSourceCount::Conflicting };
    assert(result == expected); // checks credit_interrupt_source_count_rule with owner_pause_client::check_credit_interrupt_source_count in owner_pause::credit_interrupt_requires_one_exact_source
}

fn check_credit_interrupt_source(saved: Option<(&str, &str)>, command: &str, response: &str) {
    let result = credit_interrupt_source_matches(saved, command, response);
    let ghost changed = saved matches Some((id, key)) && (id@ != command@ || key@ != response@);
    assert(result == !changed); // checks credit_interrupt_source_rule with owner_pause_client::check_credit_interrupt_source in owner_pause::credit_interrupt_requires_one_exact_source
}

fn check_credit_episode_receipt(
    payer: &str, stored: &str, refused: bool, expected: Option<CreditEpisodeReceipt<'_>>,
    actual: CreditEpisodeReceipt<'_>,
) {
    let result = credit_episode_receipt_route(payer, stored, refused, expected, actual);
    let ghost route = if payer@ != stored@ {
        CreditEpisodeReceiptRoute::WrongPayer
    } else if refused {
        CreditEpisodeReceiptRoute::UndispatchedRefusal
    } else {
        match expected {
            None => CreditEpisodeReceiptRoute::UnlistedControl,
            Some(value) if value.agent@ == actual.agent@ && value.born_at@ == actual.born_at@
                && value.turn == actual.turn && value.generation == actual.generation =>
                CreditEpisodeReceiptRoute::ConsumeReceipt,
            Some(_) => CreditEpisodeReceiptRoute::ReceiptChanged,
        }
    };
    assert(result == route); // checks credit_episode_receipt_rule with owner_pause_client::check_credit_episode_receipt in owner_pause::credit_episode_retains_exact_receipt_custody
}

fn check_credit_episode_evidence(cutoff: Option<u64>, terminal: bool) {
    let result = credit_episode_evidence(cutoff, terminal);
    let ghost exact = match cutoff {
        Some(original) => result matches CreditEpisodeEvidence::Cutoff(saved) && saved == original,
        None => if terminal { result is TerminalSource } else { result is Pending },
    };
    assert(exact); // checks credit_episode_evidence_rule with owner_pause_client::check_credit_episode_evidence in owner_pause::credit_episode_requires_cutoff_or_terminal_source
}

fn check_credit_episode_distinct(submitted: usize, indexed: usize) {
    let distinct = credit_episode_expectations_distinct(submitted, indexed);
    assert(distinct == (submitted == indexed)); // checks credit_episode_distinct_rule with owner_pause_client::check_credit_episode_distinct in owner_pause::credit_episode_distinct_and_complete
}

fn check_credit_episode_complete(remaining: usize) {
    let complete = credit_episode_expectations_complete(remaining);
    assert(complete == (remaining == 0)); // checks credit_episode_complete_rule with owner_pause_client::check_credit_episode_complete in owner_pause::credit_episode_distinct_and_complete
}

fn check_credit_source_dispatch(terminal: bool, generation: Option<u64>, expected: u64) {
    let accepted = credit_source_dispatch_matches(terminal, generation, expected);
    assert(accepted == (terminal && generation == Some(expected))); // checks credit_source_dispatch_rule with owner_pause_client::check_credit_source_dispatch in owner_pause::credit_source_requires_terminal_dispatch_generation
}

fn check_credit_source_custody(
    expected: CreditSourceCustody<'_>, observed: CreditSourceCustody<'_>, turn: u64, active: Option<u64>,
) {
    let accepted = credit_source_custody_matches(expected, observed, turn, active);
    let ghost same_custody = expected.payer@ == observed.payer@
        && expected.sandbox@ == observed.sandbox@ && expected.agent_created_at@ == observed.agent_created_at@;
    assert(accepted == (same_custody && active != Some(turn))); // checks credit_source_custody_rule with owner_pause_client::check_credit_source_custody in owner_pause::credit_source_requires_original_agent_birth_and_closed_turn
}

fn check_credit_pause_agent_ready(status: AgentStatus, turn: Option<u64>, timeout: bool, work: bool, stop: bool, unresolved: bool, first_message: bool) {
    let actual = credit_pause_agent_ready(status, turn, timeout, work, stop, unresolved, first_message);
    let idle = credit_pause_agent_ready(AgentStatus::Ready, None, false, true, false, false, false);
    let live = credit_pause_agent_ready(AgentStatus::Ready, Some(4), false, true, false, false, false);
    let starting = credit_pause_agent_ready(AgentStatus::Starting, None, false, true, false, false, false);
    assert(actual == (matches!(status, AgentStatus::Ready | AgentStatus::Paused) && turn.is_none() && !timeout && work && !stop && !unresolved && !first_message) && idle && !live && !starting); // checks credit_pause_agent_ready_rule with owner_pause_client::check_credit_pause_agent_ready in owner_pause::credit_pause_agent_requires_a_settled_turn_and_writer
}

fn check_credit_pause_cause() {
    let missing = credit_pause_cause("person", "service", 1, None);
    let zero = credit_pause_cause("person", "service", 1, Some(0));
    let later = credit_pause_cause("person", "service", 1, Some(2));
    let exact = credit_pause_cause("person", "service", 1, Some(1));
    let same_episode = credit_pause_cause("person", "service", 9, Some(1));
    assert(missing.is_none() && zero.is_none() && later.is_none() && exact.is_some() && same_episode.is_some());
    let OwnerPauseCause::CreditStop(first) = exact.unwrap();
    let OwnerPauseCause::CreditStop(later) = same_episode.unwrap();
    let first = first.key();
    let later = later.key();
    assert(first.2 == 1 && later.2 == 1); // checks credit_pause_cause_rule with owner_pause_client::check_credit_pause_cause in owner_pause::credit_pause_cause_keeps_the_exact_episode
}

fn check_credit_pause_key() {
    let cause = credit_pause_cause("a", "b", 9, Some(5));
    let OwnerPauseCause::CreditStop(episode) = cause.unwrap();
    let key = episode.key();
    assert(key.0@ == "a"@ && key.1@ == "b"@ && key.2 == 5); // checks credit_pause_key_rule with owner_pause_client::check_credit_pause_key in owner_pause::credit_pause_cause_keeps_the_exact_episode
}

fn check_credit_pause_episode_matches() {
    proof { reveal_strlit("a"); reveal_strlit("b"); reveal_strlit("s"); reveal_strlit("t"); }
    let original = credit_pause_cause("a", "s", 6, Some(6)).unwrap();
    let same = credit_pause_cause("a", "s", 8, Some(6)).unwrap();
    let newer = credit_pause_cause("a", "s", 8, Some(8)).unwrap();
    let other_person = credit_pause_cause("b", "s", 6, Some(6)).unwrap();
    let other_service = credit_pause_cause("a", "t", 6, Some(6)).unwrap();
    let same = credit_pause_episode_matches(original, same);
    let newer = credit_pause_episode_matches(original, newer);
    let other_person = credit_pause_episode_matches(original, other_person);
    let other_service = credit_pause_episode_matches(original, other_service);
    assert(same && !newer && !other_person && !other_service); // checks credit_pause_episode_matches_rule with owner_pause_client::check_credit_pause_episode_matches in owner_pause::credit_pause_drain_keeps_one_restriction_episode
}

fn check_credit_active_turns() {
    proof { reveal_with_fuel(cma_sandbox_domain::owner_pause::credit_active_turns_prefix, 6); }
    let turns = [Some(9u64), None, Some(23u64), Some(9u64)];
    let selected = credit_active_turns(&turns);
    assert(selected@ =~= seq![(0usize, 9u64), (2usize, 23u64), (3usize, 9u64)]); // checks credit_active_turns_rule with owner_pause_client::check_credit_active_turns in owner_pause::credit_pause_drain_selects_all_observed_active_turns
}

fn check_credit_drain_step() {
    let pending = credit_drain_step(CreditDrainState::Clear, CreditInterruptProgress::<u64>::Pending);
    let CreditDrainStep::Continue(state, _) = pending else {
        assert(false);
        return;
    };
    let settled = credit_drain_step(state, CreditInterruptProgress::Settled(17u64));
    let changed = credit_drain_step(state, CreditInterruptProgress::<u64>::TargetChanged);
    let unknown = credit_drain_step(state, CreditInterruptProgress::<u64>::StandingUnconfirmed);
    let ghost retained = settled matches CreditDrainStep::Continue(CreditDrainState::Pending, Some(receipt))
        && receipt == 17;
    assert(retained && changed is TargetChanged && unknown is StandingUnconfirmed); // checks credit_drain_step_rule with owner_pause_client::check_credit_drain_step in owner_pause::credit_pause_drain_keeps_the_first_pending_control
}

fn check_credit_pause_target() {
    proof {
        reveal_strlit("payer");
        reveal_strlit("other payer");
        reveal_strlit("sandbox");
        reveal_strlit("original birth");
    }
    let target = CreditPauseCoordinates {
        payer: "payer", sandbox: "sandbox", created_at: "original birth", generation: 4,
    };
    let observed = CreditPauseSnapshot {
        payer: "payer", sandbox: "sandbox", created_at: "original birth",
        status: SandboxStatus::Active, retired_at: None, generation: Some(4),
        generation_high_water: 4,
    };
    let exact = credit_pause_target_matches(target, Some(observed));
    let wrong_payer = credit_pause_target_matches(target, Some(CreditPauseSnapshot {
        payer: "other payer", ..observed
    }));
    let stale = credit_pause_target_matches(target, Some(CreditPauseSnapshot {
        generation_high_water: 5, ..observed
    }));
    let rolled = credit_pause_target_matches(target, Some(CreditPauseSnapshot {
        status: SandboxStatus::Pausing, ..observed
    }));
    let absent = credit_pause_target_matches(target, None);
    assert(exact && !wrong_payer && !stale && !rolled && !absent); // checks credit_pause_target_rule with owner_pause_client::check_credit_pause_target in owner_pause::credit_pause_fresh_drain_requires_the_original_active_target
}

fn check_credit_interrupt_target(
    target: CreditInterruptCoordinates<'_>,
    observed: CreditInterruptSnapshot<'_>,
) {
    let accepted = credit_interrupt_target_matches(target, observed);
    let ghost expected = target.payer@ == observed.payer@
        && target.sandbox@ == observed.sandbox@
        && target.agent@ == observed.agent@
        && target.created_at@ == observed.created_at@
        && observed.generation == Some(target.generation)
        && observed.active_turn == Some(target.turn)
        && target.generation > 0 && target.turn > 0;
    assert(accepted == expected); // checks credit_interrupt_target_rule with owner_pause_client::check_credit_interrupt_target in owner_pause::credit_interrupt_matches_exact_agent_generation_and_turn
}

fn check_credit_interrupt_retry(
    rejection: Option<CreditInterruptRejection>,
    dispatch_absent: bool,
    lease_absent: bool,
    observation_absent: bool,
    park_absent: bool,
    cutoff_absent: bool,
) {
    let retry = credit_interrupt_retryable(
        rejection, dispatch_absent, lease_absent, observation_absent, park_absent, cutoff_absent,
    );
    let ghost refused = rejection matches Some(CreditInterruptRejection::AuthorityRevoked)
        || rejection matches Some(CreditInterruptRejection::QueueTimeout);
    assert(retry == (refused && dispatch_absent && lease_absent && observation_absent && park_absent && cutoff_absent)); // checks credit_interrupt_retry_rule with owner_pause_client::check_credit_interrupt_retry in owner_pause::credit_interrupt_retries_only_an_undispatched_refusal
}

fn check_credit_dispatch_route(marked: bool, has_fence: bool, exact: Option<bool>) {
    let route = credit_dispatch_route(marked, has_fence, exact);
    let ghost expected = match exact {
        None if marked || has_fence => CreditDispatchRoute::ReadReservation,
        None => CreditDispatchRoute::Ordinary,
        Some(true) if marked && has_fence => CreditDispatchRoute::Credit,
        Some(_) => CreditDispatchRoute::Refuse,
    };
    assert(route == expected); // checks credit_dispatch_route_rule with owner_pause_client::check_credit_dispatch_route in owner_pause::credit_dispatch_requires_the_exact_fence
}

fn check_credit_dispatch_write(matched: u64) {
    let recorded = credit_dispatch_write_accepted(matched);
    assert(recorded == (matched == 1)); // checks credit_dispatch_write_rule with owner_pause_client::check_credit_dispatch_write in owner_pause::credit_dispatch_marker_requires_exactly_one_write
}

fn check_credit_pause_cohort(
    payer: &str,
    sandbox: &str,
    members: &[CreditPauseCohortMember<'_>],
    receipts: &[CreditPauseAgentBirth<'_>],
) {
    let decision = credit_pause_cohort(payer, sandbox, members, receipts);
    let ghost all_local = forall|k: int| 0 <= k < members@.len() ==>
        ((#[trigger] members@[k]).payer@, members@[k].sandbox@) == (payer@, sandbox@);
    let ghost all_ready = forall|k: int| 0 <= k < members@.len() ==> (#[trigger] members@[k]).ready;
    let ghost all_present = forall|r: int| 0 <= r < receipts@.len() ==>
        credit_cohort_has_birth(members@, #[trigger] receipts@[r], members@.len() as int);
    let ghost expected = if !all_local {
        CreditPauseCohort::WrongLineage
    } else if !all_ready || !all_present {
        CreditPauseCohort::Pending
    } else {
        CreditPauseCohort::Ready
    };
    assert(decision == expected); // checks credit_pause_cohort_rule with owner_pause_client::check_credit_pause_cohort in owner_pause::credit_pause_cohort_requires_every_agent_and_receipt
}

fn check_revive_credit_preflight(status: SandboxStatus, phase: Option<OpExecPhase>, runtime: bool, pending: bool) {
    let observed = revive_may_write(status, phase, runtime, pending);
    let active = revive_may_write(SandboxStatus::Active, Some(OpExecPhase::Executing), true, true);
    let paused = revive_may_write(SandboxStatus::Paused, None, false, false);
    let pausing = revive_may_write(SandboxStatus::Pausing, Some(OpExecPhase::Executing), true, false);
    let rollback = revive_may_write(SandboxStatus::Pausing, Some(OpExecPhase::FencingRollback), true, false);
    let pending_pause = revive_may_write(SandboxStatus::Reviving, Some(OpExecPhase::Executing), false, true);
    let replay = revive_may_write(SandboxStatus::Reviving, Some(OpExecPhase::Executing), false, false);
    let expected = if matches!(status, SandboxStatus::Paused) {
        true
    } else if matches!(status, SandboxStatus::Pausing) {
        runtime && matches!(phase, Some(OpExecPhase::Executing))
    } else if matches!(status, SandboxStatus::Reviving) {
        pending && phase.is_some()
    } else {
        false
    };
    assert(observed == expected && !active && paused && pausing && !rollback && pending_pause && !replay); // checks revive_may_write_rule with owner_pause_client::check_revive_credit_preflight in owner_pause::revive_preflight_keeps_read_only_replay_outside_the_gate
}

}
