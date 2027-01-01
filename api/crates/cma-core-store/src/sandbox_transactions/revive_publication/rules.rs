//! Decide which Revive is admitted, and what its publication may store.

use cma_operation_runner::fenced_timeout::OperationResource;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use cma_sandbox_domain::OpExecPhase;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Predecessor {
    Nothing,
    Current,
    Stored,
}

/// Rule — A paused Sandbox was parked by the operation that its lease names. After a rolled back Revive the row still names that operation. Any other lease parked nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(predecessor => ensures revive_predecessor_rule(status, lease, predecessor)))]
pub fn revive_predecessor(
    status: SandboxStatus,
    lease: Option<(MajorOpKind, OpExecPhase)>,
) -> Predecessor {
    match (status, lease) {
        (
            SandboxStatus::Paused,
            Some((MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback)),
        ) => Predecessor::Stored,
        (
            SandboxStatus::Paused,
            Some((
                MajorOpKind::PauseSandbox
                | MajorOpKind::ReviveSandbox
                | MajorOpKind::UpdateSandboxImage,
                _,
            )),
        ) => Predecessor::Current,
        _ => Predecessor::Nothing,
    }
}

/// Rule — The stored parking operation is a Pause or an image update that ended before the rolled back Revive began.
#[cfg_attr(verus_keep_ghost, verus_spec(parked => ensures parking_operation_rule(kind, fence, revive_fence, parked)))]
pub fn parked_before_revive(kind: MajorOpKind, fence: u64, revive_fence: u64) -> bool {
    matches!(
        kind,
        MajorOpKind::PauseSandbox | MajorOpKind::UpdateSandboxImage
    ) && fence < revive_fence
}

/// Rule — A Revive keeps only an image that names its digest.
#[cfg_attr(verus_keep_ghost, verus_spec(pinned =>
    requires image is Some ==> immutable.requires((image->0,)) && one_judgement(immutable, image->0),
    ensures pinned_image_rule(image, immutable, pinned)
))]
pub fn pinned_image(image: Option<&str>, immutable: impl FnOnce(&str) -> bool) -> Option<&str> {
    match image {
        Some(image) => {
            if immutable(image) {
                Some(image)
            } else {
                None
            }
        }
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialRenewal {
    Keep,
    Renew,
    Refuse,
}

// Rule — Keep managed credentials only if their expiry outlasts Revive and their generation clears the scope floor.
#[cfg_attr(verus_keep_ghost, verus_spec(renewal => ensures credential_renewal_rule(managed, current, deadline_ms, scope_floor, renewal)))]
pub fn credential_renewal(
    managed: bool,
    current: Option<(Option<u64>, u64)>,
    deadline_ms: i64,
    scope_floor: u64,
) -> CredentialRenewal {
    if !managed {
        return CredentialRenewal::Keep;
    }
    if deadline_ms < 0 {
        return CredentialRenewal::Refuse;
    }
    let deadline = deadline_ms as u64 / 1_000;
    match current {
        Some((Some(expires_at), generation))
            if expires_at > deadline && (scope_floor == 0 || generation > scope_floor) =>
        {
            CredentialRenewal::Keep
        }
        _ => CredentialRenewal::Renew,
    }
}

/// Rule — The planned Revive is exactly the one that the caller asked for.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires same.requires((planned, requested)) && one_comparison(same, planned, requested),
    ensures planned_revive_rule(planned, requested, same, matches)
))]
pub fn planned_revive_matches<S>(
    planned: &S,
    requested: &S,
    same: impl FnOnce(&S, &S) -> bool,
) -> bool {
    same(planned, requested)
}

/// Rule — Only an executing Revive of the Sandbox itself is published.
#[cfg_attr(verus_keep_ghost, verus_spec(publishes => ensures revive_publishes_rule(resource, kind, phase, publishes)))]
pub fn revive_publishes(
    resource: &OperationResource,
    kind: MajorOpKind,
    phase: OpExecPhase,
) -> bool {
    matches!(resource, OperationResource::Sandbox)
        && matches!(kind, MajorOpKind::ReviveSandbox)
        && matches!(phase, OpExecPhase::Executing)
}

/// Rule — An Agent takes part only with the Sandbox and the owner of the Revive.
#[cfg_attr(verus_keep_ghost, verus_spec(own => ensures revived_agent_rule(agent, sandbox, own)))]
pub fn revived_agent_is_own(agent: (&str, &str), sandbox: (&str, &str)) -> bool {
    agent.0 == sandbox.0 && agent.1 == sandbox.1
}

/// Rule — Exactly the Agents that become ready are attached to the new receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures attachment_status_rule(attached, status, matches)))]
pub fn attachment_matches_status(attached: bool, status: AgentStatus) -> bool {
    match status {
        AgentStatus::Ready => attached,
        _ => !attached,
    }
}

/// Rule — The stop of an owner is carried over only with the reopened slots, the operation that parked the Agents and the proof of its Pause.
#[cfg_attr(verus_keep_ghost, verus_spec(evidence => ensures owner_stop_rule(slots, predecessor, proof, evidence)))]
pub fn owner_stop_evidence<S, L, P>(
    slots: Option<S>,
    predecessor: Option<L>,
    proof: Option<P>,
) -> Option<(S, L, P)> {
    match (slots, predecessor, proof) {
        (Some(slots), Some(predecessor), Some(proof)) => Some((slots, predecessor, proof)),
        _ => None,
    }
}

/// Rule — A receiver counts only with a positive runtime generation.
#[cfg_attr(verus_keep_ghost, verus_spec(bound => ensures attached_generation_rule(generation, bound)))]
pub fn attached_generation(generation: Option<u64>) -> Option<u64> {
    match generation {
        Some(generation) if generation > 0 => Some(generation),
        _ => None,
    }
}

/// Rule — A reopened conversation takes the next generation, and never one below its runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures conversation_generation_rule(previous, runtime, next)))]
pub fn next_conversation_generation(previous: Option<u64>, runtime: u64) -> Option<u64> {
    match previous {
        Some(previous) if previous > 0 && previous < u64::MAX => {
            if previous + 1 > runtime {
                Some(previous + 1)
            } else {
                Some(runtime)
            }
        }
        _ => None,
    }
}

/// The receiver that answered for one Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AnsweredAgent<'a> {
    pub agent: &'a str,
    pub runtime: &'a str,
    pub boot: &'a str,
    pub fence: u64,
    pub operation: &'a str,
    pub conversation: &'a str,
}

/// The Agent and its Sandbox as they will be stored.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReopenedAgent<'a> {
    pub agent: &'a str,
    pub status: AgentStatus,
    pub conversation: Option<&'a str>,
    pub conversation_generation: Option<u64>,
    pub runtime: &'a str,
    pub boot: Option<&'a str>,
}

/// Rule — A receiver is attached only to the ready Agent that it answered for, at exactly the stored runtime, boot and conversation. Its answer names an operation and a positive fence.
#[cfg_attr(verus_keep_ghost, verus_spec(proved => ensures attachment_proof_rule(answer, agent, generation, proved)))]
pub fn attachment_is_proved(
    answer: AnsweredAgent<'_>,
    agent: ReopenedAgent<'_>,
    generation: u64,
) -> bool {
    matches!(agent.status, AgentStatus::Ready)
        && answer.agent == agent.agent
        && answer.runtime == agent.runtime
        && match agent.boot {
            Some(boot) => boot == answer.boot,
            None => false,
        }
        && answer.fence != 0
        && answer.operation != ""
        && match agent.conversation {
            Some(conversation) => conversation == answer.conversation,
            None => false,
        }
        && match agent.conversation_generation {
            Some(stored) => stored == generation,
            None => false,
        }
}

/// Rule — An Agent is attached once. A second answer for it is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(first => ensures single_attachment_rule(replaced, first)))]
pub fn is_first_attachment<T>(replaced: Option<T>) -> bool {
    match replaced {
        Some(_) => false,
        None => true,
    }
}

/// Rule — An answer attaches only an Agent of the revived Sandbox and owner, and only with its whole proof.
#[cfg_attr(verus_keep_ghost, verus_spec(proved => ensures own_attachment_rule(agent, sandbox, answer, reopened, generation, proved)))]
pub fn own_attachment_is_proved(
    agent: (&str, &str),
    sandbox: (&str, &str),
    answer: AnsweredAgent<'_>,
    reopened: ReopenedAgent<'_>,
    generation: u64,
) -> bool {
    revived_agent_is_own(agent, sandbox) && attachment_is_proved(answer, reopened, generation)
}
