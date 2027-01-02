//! Credit decisions for owner Pause and retained Revive admission.

use crate::{status::{AgentStatus, SandboxStatus}, OpExecPhase};
use cma_types::{AgentId, SandboxId};

pub mod drain;
pub mod drain_agent;
pub mod episode_receipts;
pub mod interrupt_authority;
pub mod interrupt_reservation;
pub mod pause_admission;
pub mod source_terminal;
pub mod stop_commit;

/// A stop is scoped to the observed runtime and, for an interrupt, its exact turn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditStopTarget {
    pub sandbox: SandboxId,
    pub sandbox_created_at: String,
    pub runtime_generation: u64,
    pub action: CreditStopAction,
}

/// The action authorized against the exact observed Sandbox runtime.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CreditStopAction {
    Interrupt {
        agent: AgentId,
        agent_created_at: String,
        agent_runtime_generation: u64,
        turn: u64,
    },
    Pause,
}

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("owner_pause_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum OwnerPauseCause<'a> {
    CreditStop(CreditPauseEpisode<'a>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct CreditPauseEpisode<'a> {
    person: &'a str,
    service: &'a str,
    restricted_since_revision: u64,
}

// Rule — Carry the positive episode from the standing observation if it is no later than that observation's revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures credit_pause_cause_rule(person, service, standing_revision, episode, result)
))]
pub fn credit_pause_cause<'a>(
    person: &'a str,
    service: &'a str,
    standing_revision: u64,
    episode: Option<u64>,
) -> Option<OwnerPauseCause<'a>> {
    let episode = episode?;
    if episode == 0 || episode > standing_revision {
        return None;
    }
    Some(OwnerPauseCause::CreditStop(CreditPauseEpisode {
        person,
        service,
        restricted_since_revision: episode,
    }))
}

impl CreditPauseEpisode<'_> {
    // Rule — Project the billed person, service and original restriction revision as one episode key.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures credit_pause_key_rule(self, result)
    ))]
    pub fn key(&self) -> (&str, &str, u64) {
        (self.person, self.service, self.restricted_since_revision)
    }
}

// Rule — Two credit Pause causes describe the same episode only for the same payer, service and restriction start.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures credit_pause_episode_matches_rule(left, right, equal)))]
pub fn credit_pause_episode_matches(left: OwnerPauseCause<'_>, right: OwnerPauseCause<'_>) -> bool {
    let (OwnerPauseCause::CreditStop(left), OwnerPauseCause::CreditStop(right)) = (left, right);
    left.person == right.person
        && left.service == right.service
        && left.restricted_since_revision == right.restricted_since_revision
}

/// The persisted Sandbox incarnation selected in an Active owner scan.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct CreditPauseCoordinates<'a> {
    pub payer: &'a str,
    pub sandbox: &'a str,
    pub created_at: &'a str,
    pub generation: u64,
}

/// Runtime observations from one Sandbox read before a fresh drain.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct CreditPauseSnapshot<'a> {
    pub payer: &'a str,
    pub sandbox: &'a str,
    pub created_at: &'a str,
    pub status: SandboxStatus,
    pub retired_at: Option<&'a str>,
    pub generation: Option<u64>,
    pub generation_high_water: u64,
}

// Rule — A fresh credit drain can target only the scanned Active Sandbox, payer, birth and positive retained generation.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures credit_pause_target_rule(target, observed, accepted)))]
pub fn credit_pause_target_matches(
    target: CreditPauseCoordinates<'_>,
    observed: Option<CreditPauseSnapshot<'_>>,
) -> bool {
    let Some(sandbox) = observed else {
        return false;
    };
    matches!(sandbox.status, SandboxStatus::Active)
        && sandbox.retired_at.is_none()
        && sandbox.payer == target.payer
        && sandbox.sandbox == target.sandbox
        && sandbox.created_at == target.created_at
        && target.generation > 0
        && sandbox.generation == Some(target.generation)
        && sandbox.generation_high_water == target.generation
}

/// The Agent identity and turn admitted for a targeted Credit Stop Interrupt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct CreditInterruptCoordinates<'a> {
    pub payer: &'a str,
    pub sandbox: &'a str,
    pub agent: &'a str,
    pub created_at: &'a str,
    pub generation: u64,
    pub turn: u64,
}

/// Current Agent state read from the same snapshot as the Sandbox and response.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct CreditInterruptSnapshot<'a> {
    pub payer: &'a str,
    pub sandbox: &'a str,
    pub agent: &'a str,
    pub created_at: &'a str,
    pub generation: Option<u64>,
    pub active_turn: Option<u64>,
}

// Rule — A credit Interrupt authorizes one Agent birth, conversation generation and active turn under the original payer and Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures credit_interrupt_target_rule(target, observed, accepted)))]
pub fn credit_interrupt_target_matches(
    target: CreditInterruptCoordinates<'_>,
    observed: CreditInterruptSnapshot<'_>,
) -> bool {
    target.generation > 0
        && target.turn > 0
        && observed.payer == target.payer
        && observed.sandbox == target.sandbox
        && observed.agent == target.agent
        && observed.created_at == target.created_at
        && observed.generation == Some(target.generation)
        && observed.active_turn == Some(target.turn)
}

// Rule — Only an Interrupt for the original payer, Sandbox, Agent birth, conversation generation and active turn may proceed.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures credit_interrupt_action_target_rule(payer, sandbox, action, observed, accepted)))]
pub fn credit_interrupt_action_target_matches(
    payer: &str,
    sandbox: &str,
    action: &CreditStopAction,
    observed: CreditInterruptSnapshot<'_>,
) -> bool {
    let CreditStopAction::Interrupt {
        agent,
        agent_created_at,
        agent_runtime_generation,
        turn,
    } = action
    else {
        return false;
    };
    credit_interrupt_target_matches(
        CreditInterruptCoordinates {
            payer,
            sandbox,
            agent: agent.0.as_str(),
            created_at: agent_created_at.as_str(),
            generation: *agent_runtime_generation,
            turn: *turn,
        },
        observed,
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum CreditInterruptRejection {
    QueueTimeout,
    SandboxReviveTimeout,
    AuthorityRevoked,
    AuthorityUnavailable,
    CredentialSetupRequired,
    ConnectionsRequired,
    AgentUnavailable,
    TargetTurnChanged,
    RuntimeUnavailable,
    RuntimeLost,
    ExecutionFailed,
    OwnerBudgetExhausted,
    TurnBudgetExhausted,
    BudgetUnavailable,
    PlatformBudgetExhausted,
    SessionCapacityUnavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CreditInterruptStatus {
    Queued,
    InProgress,
    WaitingAction,
    Completed,
    Failed,
    Cancelled,
}

// Rule — Only a failed credit Interrupt refused before taking effect can be replaced.
#[cfg_attr(verus_keep_ghost, verus_spec(retry => ensures credit_interrupt_retry_rule(status, rejection, dispatch_absent, lease_absent, observation_absent, reconciliation_park_absent, cutoff_absent, retry)))]
pub fn credit_interrupt_retryable(
    status: CreditInterruptStatus,
    rejection: Option<CreditInterruptRejection>,
    dispatch_absent: bool,
    lease_absent: bool,
    observation_absent: bool,
    reconciliation_park_absent: bool,
    cutoff_absent: bool,
) -> bool {
    matches!(status, CreditInterruptStatus::Failed) && matches!(
        rejection,
        Some(CreditInterruptRejection::AuthorityRevoked | CreditInterruptRejection::QueueTimeout)
    ) && dispatch_absent && lease_absent && observation_absent && reconciliation_park_absent && cutoff_absent
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreditDispatchRoute {
    Ordinary,
    ReadReservation,
    Credit,
    Refuse,
}

// Rule — Once either side requires credit authorization, dispatch requires the exact durable reservation and its issued fence.
#[cfg_attr(verus_keep_ghost, verus_spec(route =>
    requires credit_dispatch_route_one_answer(reservation_marker, dispatch_marker, fence, retained, equal),
    ensures credit_dispatch_route_rule(reservation_marker, dispatch_marker, fence, retained, equal, route),
))]
pub fn credit_dispatch_route<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    reservation_marker: bool,
    dispatch_marker: bool,
    fence: Option<&'a T>,
    retained: Option<Option<&'a T>>,
    equal: F,
) -> CreditDispatchRoute {
    let marked = reservation_marker || dispatch_marker;
    match (marked, fence, retained) {
        (false, None, None) => CreditDispatchRoute::Ordinary,
        (_, _, None) => CreditDispatchRoute::ReadReservation,
        (true, Some(issued), Some(Some(observed))) => {
            if equal(observed, issued) {
                CreditDispatchRoute::Credit
            } else {
                CreditDispatchRoute::Refuse
            }
        }
        (_, _, Some(_)) => CreditDispatchRoute::Refuse,
    }
}

// Rule — A credit dispatch marker has been recorded only when exactly one command matched.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures credit_dispatch_write_rule(matched, accepted)))]
pub fn credit_dispatch_write_accepted(matched: u64) -> bool {
    matched == 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CreditPauseAgentBirth<'a> {
    pub agent: &'a str,
    pub created_at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CreditPauseCohortMember<'a> {
    pub payer: &'a str,
    pub sandbox: &'a str,
    pub birth: CreditPauseAgentBirth<'a>,
    pub ready: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreditPauseCohort {
    WrongLineage,
    Pending,
    Ready,
}

// Rule — A complete Pause cohort has only the selected Sandbox's ready Agents and includes every receipt's exact Agent birth.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credit_pause_cohort_rule(payer, sandbox, members@, receipts@, result)))]
pub fn credit_pause_cohort(
    payer: &str,
    sandbox: &str,
    members: &[CreditPauseCohortMember<'_>],
    receipts: &[CreditPauseAgentBirth<'_>],
) -> CreditPauseCohort {
    let mut all_ready = true;
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= members.len(),
            forall|k: int| 0 <= k < i ==> credit_cohort_lineage(payer, sandbox, #[trigger] members@[k]),
            all_ready <==> (forall|k: int| 0 <= k < i ==> (#[trigger] members@[k]).ready),
        decreases members.len() - i
    ))]
    while i < members.len() {
        let member = members[i];
        if member.payer != payer || member.sandbox != sandbox {
            return CreditPauseCohort::WrongLineage;
        }
        all_ready = all_ready && member.ready;
        i += 1;
    }
    if !all_ready {
        return CreditPauseCohort::Pending;
    }

    let mut inspected = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            inspected <= receipts.len(),
            forall|k: int| 0 <= k < members.len() ==> credit_cohort_lineage(payer, sandbox, #[trigger] members@[k]),
            forall|k: int| 0 <= k < members.len() ==> (#[trigger] members@[k]).ready,
            forall|k: int| 0 <= k < inspected ==> credit_cohort_has_birth(members@, #[trigger] receipts@[k], members.len() as int),
        decreases receipts.len() - inspected
    ))]
    while inspected < receipts.len() {
        let receipt = receipts[inspected];
        let mut found = false;
        let mut j = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                j <= members.len(),
                inspected < receipts.len(),
                receipt == receipts@[inspected as int],
                forall|k: int| 0 <= k < members.len() ==> credit_cohort_lineage(payer, sandbox, #[trigger] members@[k]),
                found <==> credit_cohort_has_birth(members@, receipt, j as int),
            decreases members.len() - j
        ))]
        while j < members.len() && !found {
            let birth = members[j].birth;
            found = birth.agent == receipt.agent && birth.created_at == receipt.created_at;
            j += 1;
        }
        if !found {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(j == members.len());
                assert(!credit_cohort_has_birth(members@, receipts@[inspected as int], members.len() as int));
                assert(!(forall|k: int| 0 <= k < receipts.len() ==> credit_cohort_has_birth(members@, #[trigger] receipts@[k], members.len() as int)));
            }
            return CreditPauseCohort::Pending;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(credit_cohort_has_birth(members@, receipt, members.len() as int)) by {
                let k = choose |k: int| 0 <= k < j && credit_cohort_same_birth((#[trigger] members@[k]).birth, receipt);
                assert(0 <= k < members.len());
            }
        }
        inspected += 1;
    }
    CreditPauseCohort::Ready
}

// Rule — Select all active turns with their original Agent generations in roster order, or refuse an incomplete active Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures credit_active_turns_rule(roster@, selected)))]
pub fn credit_active_turns(
    roster: &[(Option<u64>, Option<u64>)],
) -> Option<Vec<(usize, u64, u64)>> {
    let mut selected = Vec::new();
    let mut index = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(selected@ =~= Seq::<(usize, u64, u64)>::empty()); }
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= roster@.len(),
        selected@ == credit_active_turns_prefix(roster@, index as int),
        forall|i: int| 0 <= i < index ==> !credit_turn_missing_generation(#[trigger] roster@[i]),
        decreases roster@.len() - index,
    ))]
    while index < roster.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost previous = selected@; }
        let (turn, generation) = roster[index];
        if let Some(turn) = turn {
            let Some(generation) = generation else {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(credit_turn_missing_generation(roster@[index as int]));
                    assert(exists|i: int| 0 <= i < roster@.len() &&
                        credit_turn_missing_generation(#[trigger] roster@[i]));
                }
                return None;
            };
            selected.push((index, turn, generation));
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(!credit_turn_missing_generation(roster@[index as int]));
            assert(selected@ == match roster@[index as int] {
                (Some(turn), Some(generation)) => previous.push((index, turn, generation)),
                _ => previous,
            });
            assert(credit_active_turns_prefix(roster@, index as int + 1) == selected@);
        }
        index += 1;
    }
    Some(selected)
}

/// Durable outcome of a targeted interrupt for one Agent incarnation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreditInterruptProgress<R> {
    Settled(R),
    Pending,
    TargetChanged,
    StandingUnconfirmed,
}

/// Whether any previously visited Agent still needs to drain.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreditDrainState {
    Clear,
    Pending,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreditDrainStep<R> {
    Continue(CreditDrainState, Option<R>),
    TargetChanged,
    StandingUnconfirmed,
}

// Rule — Preserve each exact settled receipt and any earlier pending drain, and stop on changed custody or standing.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures credit_drain_step_rule(state, progress, step)))]
pub fn credit_drain_step<R>(
    state: CreditDrainState,
    progress: CreditInterruptProgress<R>,
) -> CreditDrainStep<R> {
    match progress {
        CreditInterruptProgress::Settled(receipt) => CreditDrainStep::Continue(state, Some(receipt)),
        CreditInterruptProgress::Pending => CreditDrainStep::Continue(CreditDrainState::Pending, None),
        CreditInterruptProgress::TargetChanged => CreditDrainStep::TargetChanged,
        CreditInterruptProgress::StandingUnconfirmed => CreditDrainStep::StandingUnconfirmed,
    }
}

// Rule — Preflight a new Revive, an executing Pause with its runtime still present, or a running Revive with a pending recovery Pause.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revive_may_write_rule(status, phase, has_runtime, resume_pause, result)
))]
pub fn revive_may_write(
    status: SandboxStatus,
    phase: Option<OpExecPhase>,
    has_runtime: bool,
    resume_pause: bool,
) -> bool {
    match status {
        SandboxStatus::Paused => true,
        SandboxStatus::Pausing => has_runtime && matches!(phase, Some(OpExecPhase::Executing)),
        SandboxStatus::Reviving => resume_pause && phase.is_some(),
        _ => false,
    }
}

// Rule — Admit a Ready or Paused Agent only after the turn, timeout, writing and stop request are clear.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures credit_pause_agent_ready_rule(status, turn, timeout, settled_work, stop, unresolved, first_message, result)
))]
pub fn credit_pause_agent_ready(
    status: AgentStatus,
    turn: Option<u64>,
    timeout: bool,
    settled_work: bool,
    stop: bool,
    unresolved: bool,
    first_message: bool,
) -> bool {
    matches!(status, AgentStatus::Ready | AgentStatus::Paused)
        && turn.is_none()
        && !timeout
        && settled_work
        && !stop
        && !unresolved
        && !first_message
}
