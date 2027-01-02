//! Drain the current Sandbox incarnation before the guarded credit Pause.

use cma_core_store::credit_standing::owner_pause::drain::credit_drain_completion;
use cma_core_store::credit_standing::owner_pause::pause_admission::credit_pause_action_allowed;
use cma_core_store::credit_standing::owner_pause::{
    credit_active_turns, credit_drain_step, credit_pause_episode_matches,
    credit_pause_target_matches, CreditDrainState, CreditDrainStep, CreditPauseCoordinates,
    CreditPauseSnapshot, OwnerPauseCause,
};
use cma_core_store::credit_standing::{CreditStopAction, CreditStopTarget};
use layer2_core::sandbox::store::{SandboxStore, SandboxStoreError};
use layer2_core::SubjectId;

use crate::store::{
    credit_stop::{
        CreditInterruptProgress, CreditInterruptReceipt, CreditPauseAuthority, CreditPauseProgress,
    },
    MongoSandboxStore,
};

use super::SandboxWorker;

impl SandboxWorker {
    // formal: blocked — Recheck the exact MongoDB target before deriving Interrupts from its bounded Agent roster. | Async MongoDB target and roster reads | Check the original action and target before reading the roster. Pass every Agent's original turn and generation to credit_active_turns before issuing an Interrupt. | sandbox::worker_tests::lifecycle_queue_tests::credit_pause_worker_checks_the_original_payer_and_generation
    pub(crate) async fn drain_and_admit_credit_pause(
        &self,
        store: &MongoSandboxStore,
        payer: &SubjectId,
        target: &CreditStopTarget,
    ) -> Result<CreditPauseProgress, SandboxStoreError> {
        if !credit_pause_action_allowed(&target.action) {
            return Ok(CreditPauseProgress::TargetChanged);
        }
        let Some(current) = store.get_sandbox(&target.sandbox).await? else {
            return Ok(CreditPauseProgress::TargetChanged);
        };
        let snapshot = CreditPauseSnapshot {
            payer: current.owner.as_str(),
            sandbox: current.id.as_str(),
            created_at: &current.created_at,
            status: current.status,
            retired_at: current.retired_at.as_deref(),
            generation: current
                .runtime
                .as_ref()
                .and_then(|runtime| runtime.provision_generation),
            generation_high_water: current.lifecycle.runtime_generation_high_water,
        };
        if !credit_pause_target_matches(
            CreditPauseCoordinates {
                payer: payer.as_str(),
                sandbox: target.sandbox.as_str(),
                created_at: &target.sandbox_created_at,
                generation: target.runtime_generation,
            },
            Some(snapshot),
        ) {
            return Ok(CreditPauseProgress::TargetChanged);
        }
        let roster = self.lifecycle_agents(&current).await?;
        let observations = roster
            .iter()
            .map(|agent| {
                (
                    agent.conversation.active_turn,
                    agent.conversation.runtime_generation,
                )
            })
            .collect::<Vec<_>>();
        let selected = credit_active_turns(&observations).ok_or_else(|| {
            SandboxStoreError::Corrupt(
                "credit Pause observed an active turn without an Agent generation".into(),
            )
        })?;
        let turns = selected
            .into_iter()
            .map(|(index, turn, agent_runtime_generation)| {
                let agent = &roster[index];
                CreditStopAction::Interrupt {
                    agent: agent.id.clone(),
                    agent_created_at: agent.created_at.clone(),
                    agent_runtime_generation,
                    turn,
                }
            })
            .collect();
        drain_credit_turns(&CreditPauseStore { store, payer }, target, turns).await
    }
}

#[async_trait::async_trait]
trait CreditPausePort: Sync {
    type Authority: Copy + Send;

    fn cause(&self, authority: Self::Authority) -> OwnerPauseCause<'_>;

    async fn refresh(&self) -> Result<Option<Self::Authority>, SandboxStoreError>;
    async fn interrupt(
        &self,
        target: &CreditStopTarget,
        authority: Self::Authority,
    ) -> Result<CreditInterruptProgress, SandboxStoreError>;
    async fn pause(
        &self,
        target: &CreditStopTarget,
        authority: Self::Authority,
        settled: &[CreditInterruptReceipt],
    ) -> Result<CreditPauseProgress, SandboxStoreError>;
}

// formal: blocked — Drive targeted Interrupts in roster order and refresh before the Pause write. | Async credit standing and control port | Pass the ordered observations to credit_drain_completion and use credit_pause_episode_matches before issuing Pause. | sandbox::worker::lifecycle::credit_pause::tests::credit_drain_refreshes_after_the_exact_original_turns_settle
async fn drain_credit_turns(
    port: &impl CreditPausePort,
    target: &CreditStopTarget,
    turns: Vec<CreditStopAction>,
) -> Result<CreditPauseProgress, SandboxStoreError> {
    use CreditPauseProgress::{PendingDrain, StandingUnconfirmed, TargetChanged};

    let mut replies = Vec::with_capacity(turns.len());
    let drain_authority = if turns.is_empty() {
        None
    } else {
        let Some(authority) = port.refresh().await? else {
            return Ok(StandingUnconfirmed);
        };
        for action in turns {
            let interrupt = CreditStopTarget {
                sandbox: target.sandbox.clone(),
                sandbox_created_at: target.sandbox_created_at.clone(),
                runtime_generation: target.runtime_generation,
                action,
            };
            let progress = port.interrupt(&interrupt, authority).await?;
            match credit_drain_step(CreditDrainState::Clear, progress) {
                CreditDrainStep::Continue(_, receipt) => replies.push(receipt),
                CreditDrainStep::TargetChanged => return Ok(TargetChanged),
                CreditDrainStep::StandingUnconfirmed => return Ok(StandingUnconfirmed),
            }
        }
        Some(authority)
    };
    let Some(settled) = credit_drain_completion(replies) else {
        return Ok(PendingDrain);
    };
    let Some(authority) = port.refresh().await? else {
        return Ok(StandingUnconfirmed);
    };
    if drain_authority.is_some_and(|earlier| {
        !credit_pause_episode_matches(port.cause(earlier), port.cause(authority))
    }) {
        return Ok(PendingDrain);
    }
    port.pause(target, authority, &settled).await
}

struct CreditPauseStore<'a> {
    store: &'a MongoSandboxStore,
    payer: &'a SubjectId,
}

#[async_trait::async_trait]
impl<'a> CreditPausePort for CreditPauseStore<'a> {
    type Authority = CreditPauseAuthority<'a>;

    // formal: no decision — Borrow the closed restriction cause from this authority.
    fn cause(&self, authority: Self::Authority) -> OwnerPauseCause<'_> {
        authority.cause()
    }

    // formal: no decision — Forward the persisted payer to the standing port.
    async fn refresh(&self) -> Result<Option<Self::Authority>, SandboxStoreError> {
        self.store.refresh_credit_pause(self.payer).await
    }

    // formal: no decision — Forward the exact target and authority to the guarded control writer.
    async fn interrupt(
        &self,
        target: &CreditStopTarget,
        authority: Self::Authority,
    ) -> Result<CreditInterruptProgress, SandboxStoreError> {
        self.store.reserve_credit_interrupt(target, authority).await
    }

    // formal: no decision — Forward the exact receipts to the guarded Pause writer.
    async fn pause(
        &self,
        target: &CreditStopTarget,
        authority: Self::Authority,
        settled: &[CreditInterruptReceipt],
    ) -> Result<CreditPauseProgress, SandboxStoreError> {
        self.store
            .admit_owner_credit_pause(target, authority, settled)
            .await
    }
}

#[cfg(test)]
#[path = "credit_pause_tests.rs"]
mod tests;
