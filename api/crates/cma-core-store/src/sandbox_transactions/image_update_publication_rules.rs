//! Decide when the end of an image update is published and what its answer must cover.

use super::image_update_terminal_rules::ended_phase;
use super::revive_publication::rules::revived_agent_is_own;
use cma_operation_runner::fenced_timeout::Confirmed;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_domain::OpExecPhase;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("image_update_publication_rules_spec.rs");

/// Rule — Only an image update in its rollback ends paused, and only with its own proof. The proof is compared only for such an update.
#[cfg_attr(verus_keep_ghost, verus_spec(pauses =>
    requires kind is UpdateSandboxImage && phase is FencingRollback ==> proved.requires(()) && one_late(proved),
    ensures update_pauses_rule(kind, phase, proved, pauses)
))]
pub fn update_pauses(kind: MajorOpKind, phase: OpExecPhase, proved: impl FnOnce() -> bool) -> bool {
    matches!(kind, MajorOpKind::UpdateSandboxImage)
        && matches!(phase, OpExecPhase::FencingRollback)
        && proved()
}

/// Rule — The suspended runtime is the original one. It has the generation of the rollback, or it is unchanged. The whole runtime is compared only at another generation.
#[cfg_attr(verus_keep_ghost, verus_spec(original =>
    requires suspended.0@ == held.0@ && suspended.1@ == held.1@ && generation != leg ==> unchanged.requires(()) && one_late(unchanged),
    ensures suspended_original_rule(suspended, held, generation, leg, unchanged, original)
))]
pub fn suspended_is_original(
    suspended: (&str, &str),
    held: (&str, &str),
    generation: u64,
    leg: u64,
    unchanged: impl FnOnce() -> bool,
) -> bool {
    suspended.0 == held.0 && suspended.1 == held.1 && (generation == leg || unchanged())
}

/// Rule — Only an image update is reopened, on the target while it runs and on the original in its rollback.
#[cfg_attr(verus_keep_ghost, verus_spec(reopens => ensures update_reopens_rule(kind, phase, rolled_back, reopens)))]
pub fn update_reopens(kind: MajorOpKind, phase: OpExecPhase, rolled_back: bool) -> bool {
    let expected = matches!(
        (ended_phase(rolled_back), phase),
        (OpExecPhase::FencingRollback, OpExecPhase::FencingRollback)
            | (OpExecPhase::Executing, OpExecPhase::Executing)
    );
    matches!(kind, MajorOpKind::UpdateSandboxImage) && expected
}

/// Rule — Only a holder with a stale fence looks for the Pause that continues its update.
#[cfg_attr(verus_keep_ghost, verus_spec(looks => ensures continued_pause_sought_rule(refused, looks)))]
pub fn looks_for_continued_pause(refused: &Confirmed<()>) -> bool {
    matches!(refused, Confirmed::StaleFence)
}

/// Rule — The update is confirmed by the Pause that continues it. Without one its fence stays stale.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures continued_pause_rule(pause, answer)))]
pub fn continued_pause<T>(pause: Option<T>) -> Confirmed<()> {
    match pause {
        Some(_) => Confirmed::Replayed(()),
        None => Confirmed::StaleFence,
    }
}

/// Rule — An update reopens only paused Agents of its own Sandbox and owner.
#[cfg_attr(verus_keep_ghost, verus_spec(reopens => ensures reopening_agent_rule(agent, sandbox, status, reopens)))]
pub fn agent_reopens(agent: (&str, &str), sandbox: (&str, &str), status: AgentStatus) -> bool {
    revived_agent_is_own(agent, sandbox) && matches!(status, AgentStatus::Paused)
}

/// Rule — The reopened Agents are published only when every one of them reopens, wherever it stands in the list.
#[cfg_attr(verus_keep_ghost, verus_spec(reopens => ensures every_agent_reopens_rule(agents@, sandbox, reopens)))]
pub fn every_agent_reopens(agents: &[((&str, &str), AgentStatus)], sandbox: (&str, &str)) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= agents.len(),
            forall |i: int| 0 <= i < index ==> reopening_agent_rule((#[trigger] agents@[i]).0, sandbox, agents@[i].1, true),
        decreases agents.len() - index
    ))]
    while index < agents.len() {
        let (agent, status) = agents[index];
        if !agent_reopens(agent, sandbox, status) {
            return false;
        }
        index += 1;
    }
    true
}

/// Rule — The answer has as many Agents as are held and exactly the deletions that were sent. The deletions are compared only with the full number of Agents.
#[cfg_attr(verus_keep_ghost, verus_spec(complete =>
    requires answered == held ==> same_deletions.requires(()) && one_late(same_deletions),
    ensures complete_answer_rule(answered, held, same_deletions, complete)
))]
pub fn answer_is_complete(
    answered: usize,
    held: usize,
    same_deletions: impl FnOnce() -> bool,
) -> bool {
    answered == held && same_deletions()
}

/// Rule — The original is reopened only when exactly its own row recorded the receipt before the deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(recorded => ensures anchor_recorded_rule(matched, recorded)))]
pub fn anchor_is_recorded(matched: u64) -> bool {
    matched == 1
}
