//! Credit Pause authority and exact drain receipts at the Store boundary.

use cma_core_store::credit_standing::owner_pause::stop_commit::CreditStopCommit;
use cma_core_store::credit_standing::owner_pause::{
    credit_interrupt_action_target_matches, credit_pause_cause, credit_pause_target_matches,
    CreditInterruptSnapshot, CreditPauseCoordinates, CreditPauseSnapshot, OwnerPauseCause,
};
use cma_core_store::credit_standing::{CreditObservation, CreditStopAction, CreditStopTarget};
use layer2_core::ids::AgentCommandId;
use layer2_core::resource_access::ResourcePolicyFence;
use layer2_core::sandbox::agent_io::{
    CommandLedgerError, CreditInterruptReservation, TargetedResponse,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, Sandbox};
use layer2_core::{AgentId, SubjectId};

use super::sandbox_mongo::CommitOutcome;
use super::{mongo_request_unavailable, MongoSandboxStore};

// formal: no decision — Carry the commit disposition and original driver error into the credit stop rule.
pub(in crate::store) fn credit_commit(
    commit: CommitOutcome,
) -> CreditStopCommit<mongodb::error::Error> {
    match commit {
        CommitOutcome::Committed => CreditStopCommit::Committed,
        CommitOutcome::Retry(_) => CreditStopCommit::Retry,
        CommitOutcome::Unknown(error) => CreditStopCommit::Unknown(error),
        CommitOutcome::Failed(error) => CreditStopCommit::Failed(error),
    }
}

#[derive(Clone, Copy)]
pub(crate) struct CreditPauseAuthority<'a> {
    pub(super) cause: OwnerPauseCause<'a>,
    pub(super) observation: CreditObservation,
}

pub(crate) struct CreditInterruptReceipt {
    pub(crate) agent: AgentId,
    pub(crate) agent_created_at: String,
    pub(crate) agent_runtime_generation: u64,
    pub(crate) turn: u64,
    pub(crate) command: AgentCommandId,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct CreditInterruptAuthority {
    pub(crate) payer: SubjectId,
    pub(crate) service: String,
    pub(crate) episode: u64,
    pub(crate) target: CreditStopTarget,
    pub(crate) response: TargetedResponse,
    pub(crate) command: AgentCommandId,
    pub(crate) policy: ResourcePolicyFence,
    pub(in crate::store) attempt: u64,
}

impl CreditInterruptAuthority {
    // formal: no decision — Project the durable reservation into the Access port's shared type.
    pub(in crate::store) fn into_reservation(
        self,
    ) -> Result<CreditInterruptReservation, CommandLedgerError> {
        let CreditStopAction::Interrupt {
            agent,
            agent_created_at,
            agent_runtime_generation,
            ..
        } = self.target.action
        else {
            return Err(CommandLedgerError::Corrupt);
        };
        Ok(CreditInterruptReservation {
            payer: self.payer,
            service: self.service,
            restricted_since_revision: self.episode,
            command: self.command,
            policy: self.policy,
            agent,
            agent_created_at,
            agent_runtime_generation,
            sandbox_runtime_generation: self.target.runtime_generation,
            response: self.response,
        })
    }
}

// formal: blocked — Bind a fresh stop to the original Active Sandbox. | Sandbox aggregate and external Sandbox Domain rule | Pass the original birth and generation and the actual payer, status, retirement and runtime fields to credit_pause_target_matches. | store::sandbox_controls::atomic_pause_revive::credit_tests::credit_pause_requires_current_standing_and_replays_exact_target
pub(super) fn matches_active_target(
    payer: &str,
    target: &CreditStopTarget,
    parent: &Sandbox,
) -> bool {
    credit_pause_target_matches(
        CreditPauseCoordinates {
            payer,
            sandbox: target.sandbox.as_str(),
            created_at: &target.sandbox_created_at,
            generation: target.runtime_generation,
        },
        Some(CreditPauseSnapshot {
            payer: parent.owner.as_str(),
            sandbox: parent.id.as_str(),
            created_at: &parent.created_at,
            status: parent.status,
            retired_at: parent.retired_at.as_deref(),
            generation: parent
                .runtime
                .as_ref()
                .and_then(|runtime| runtime.provision_generation),
            generation_high_water: parent.lifecycle.runtime_generation_high_water,
        }),
    )
}

impl CreditPauseAuthority<'_> {
    // formal: blocked — Derive the stable key for the exact episode and Sandbox generation. | Canonical serialization and digest helper | Pass the original CreditPauseEpisode key and retained Sandbox coordinates to sandbox_key. | store::sandbox_controls::atomic_pause_revive::credit_tests::credit_pause_requires_current_standing_and_replays_exact_target
    pub(super) fn sandbox_key(
        self,
        target: &CreditStopTarget,
    ) -> Result<String, SandboxStoreError> {
        let OwnerPauseCause::CreditStop(episode) = self.cause;
        sandbox_key(episode.key(), target)
    }
}

// formal: no decision — Pass the original action and observed Agent to cma_sandbox_domain::owner_pause::credit_interrupt_action_target_matches.
pub(super) fn matches_active_interrupt(
    payer: &str,
    target: &CreditStopTarget,
    observed: &Agent,
) -> bool {
    credit_interrupt_action_target_matches(
        payer,
        target.sandbox.as_str(),
        &target.action,
        CreditInterruptSnapshot {
            payer: observed.owner.as_str(),
            sandbox: observed.sandbox_id.as_str(),
            agent: observed.id.as_str(),
            created_at: &observed.created_at,
            generation: observed.conversation.runtime_generation,
            active_turn: observed.conversation.active_turn,
        },
    )
}

// formal: no decision — Serialize the same episode and Sandbox coordinates for admission and readback.
pub(super) fn sandbox_key(
    episode: (&str, &str, u64),
    target: &CreditStopTarget,
) -> Result<String, SandboxStoreError> {
    layer2_core::profiles::content_digest(&(
        episode,
        &target.sandbox,
        &target.sandbox_created_at,
        target.runtime_generation,
    ))
    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

impl<'a> CreditPauseAuthority<'a> {
    // formal: no decision — Project the existing closed episode cause.
    pub(crate) fn cause(self) -> OwnerPauseCause<'a> {
        self.cause
    }
}

pub(crate) type CreditInterruptProgress =
    cma_core_store::credit_standing::owner_pause::CreditInterruptProgress<CreditInterruptReceipt>;

pub(crate) use cma_usage::credit_active_sweep::CreditPauseProgress;

impl MongoSandboxStore {
    // formal: blocked — Qualify a fresh restriction for the original payer and configured service. | Async standing port and external Sandbox Domain rule | Pass the observed revision and episode to credit_pause_cause only when the service and restriction are available. | store::sandbox_controls::atomic_pause_revive::credit_tests::credit_pause_requires_current_standing_and_replays_exact_target
    pub(crate) async fn refresh_credit_pause<'a>(
        &'a self,
        payer: &'a SubjectId,
    ) -> Result<Option<CreditPauseAuthority<'a>>, SandboxStoreError> {
        let Some(standing) = self.credit_standing() else {
            return Ok(None);
        };
        let Some(service) = standing.credit_stop_service() else {
            return Ok(None);
        };
        let Some(observation) = standing
            .refresh_restriction(payer)
            .await
            .map_err(mongo_request_unavailable)?
        else {
            return Ok(None);
        };
        Ok(credit_pause_cause(
            payer.as_str(),
            service,
            observation.revision,
            observation.restricted_since_revision,
        )
        .map(|cause| CreditPauseAuthority { cause, observation }))
    }
}

#[cfg(test)]
mod interrupt_match_tests {
    use super::*;
    use crate::store::sandbox_maintenance::mongo_integration_tests::{active_sandbox, ready_agent};

    #[test]
    fn interrupt_match_requires_interrupt_action_and_the_original_agent_and_turn() {
        let parent = active_sandbox("sbx_credit_target");
        let mut agent = ready_agent(&parent, "agt_credit_target");
        agent.conversation.active_turn = Some(9);
        let target = CreditStopTarget {
            sandbox: parent.id.clone(),
            sandbox_created_at: parent.created_at.clone(),
            runtime_generation: 1,
            action: CreditStopAction::Interrupt {
                agent: agent.id.clone(),
                agent_created_at: agent.created_at.clone(),
                agent_runtime_generation: 1,
                turn: 9,
            },
        };
        assert!(matches_active_interrupt(
            parent.owner.as_str(),
            &target,
            &agent
        ));
        assert!(!matches_active_interrupt("another-owner", &target, &agent));

        let pause = CreditStopTarget {
            action: CreditStopAction::Pause,
            ..target.clone()
        };
        assert!(!matches_active_interrupt(
            parent.owner.as_str(),
            &pause,
            &agent
        ));

        let mut replaced = agent.clone();
        replaced.created_at.push_str("-new");
        assert!(!matches_active_interrupt(
            parent.owner.as_str(),
            &target,
            &replaced
        ));

        agent.conversation.active_turn = Some(10);
        assert!(!matches_active_interrupt(
            parent.owner.as_str(),
            &target,
            &agent
        ));
    }
}
