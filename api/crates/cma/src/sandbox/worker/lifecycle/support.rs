use std::time::{Duration, SystemTime};

use layer2_core::rfc3339_at;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    PageRequest, SandboxLifecycleAgentMutation, SandboxLifecycleAgentScope,
    SandboxLifecycleMutation, SandboxMutationGuard, SandboxStore, SandboxStoreError,
    MAX_SANDBOX_LIFECYCLE_AGENTS,
};
use layer2_core::sandbox::{Agent, Sandbox, SandboxEventKind};

use super::super::support::WorkerFailure;
use super::super::SandboxWorker;
use crate::sandbox::worker::fenced_timeout::PhaseBError;
use layer3_adapter::AdapterError;

impl SandboxWorker {
    #[cfg(test)]
    pub(in crate::sandbox) async fn quiesce_unpublished_runtime_for_test(
        &self,
        claim: Sandbox,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        self.quiesce_unpublished_runtime_for_legacy_fixture(claim, now)
            .await
    }

    pub(super) async fn lifecycle_agents(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Vec<Agent>, SandboxStoreError> {
        let mut agents = Vec::new();
        let mut cursor = None;
        loop {
            let page = self
                .dependencies
                .store
                .sandbox_agents(
                    &sandbox.id,
                    &PageRequest::new(200, cursor).map_err(|_| SandboxStoreError::InvalidPage)?,
                )
                .await?;
            agents.extend(page.items);
            if agents.len() > MAX_SANDBOX_LIFECYCLE_AGENTS {
                return Err(SandboxStoreError::Corrupt(
                    "sandbox has too many lifecycle agents".into(),
                ));
            }
            let Some(next) = page.next else {
                break;
            };
            cursor = Some(next);
        }
        if agents
            .iter()
            .any(|agent| agent.sandbox_id != sandbox.id || agent.owner != sandbox.owner)
        {
            return Err(SandboxStoreError::Corrupt(
                "sandbox lifecycle agent lineage is inconsistent".into(),
            ));
        }
        Ok(agents)
    }

    pub(super) async fn commit_lifecycle_phase(
        &self,
        current: &Sandbox,
        next: Sandbox,
        agents: Vec<SandboxLifecycleAgentMutation>,
        agent_scope: SandboxLifecycleAgentScope,
        at: String,
        events: Vec<SandboxEventKind>,
    ) -> Result<(), SandboxStoreError> {
        let mutation = SandboxLifecycleMutation {
            guard: SandboxMutationGuard::capture(current),
            sandbox: next,
            agents,
            agent_scope,
            appended_at: at,
            events,
        };
        // Pure retry publication has no runtime/credential effect and remains
        // possible after human authority disappears. Every advancing revival
        // phase fences the same human grant inside its Agent/Sandbox commit.
        let retry = mutation.sandbox.lifecycle == current.lifecycle
            && mutation.sandbox.runtime == current.runtime
            && mutation.sandbox.credential == current.credential
            && mutation.sandbox.status == current.status
            && mutation.agents.is_empty()
            && mutation.events.is_empty();
        if !retry
            && current
                .in_flight_operation()
                .is_some_and(|lease| lease.op_kind == MajorOpKind::ReviveSandbox)
        {
            match self
                .dependencies
                .credentials
                .commit_channel_phase(current, &mutation)
                .await
            {
                Ok(true) => return Ok(()),
                Ok(false) => {}
                Err(_) => {
                    return Err(SandboxStoreError::Unavailable(
                        "Channel revival publication requires current original human authority"
                            .into(),
                    ))
                }
            }
        }
        self.dependencies
            .store
            .commit_sandbox_lifecycle(mutation)
            .await
    }

    pub(super) async fn complete_sandbox_only_phase(
        &self,
        current: Sandbox,
        next: Sandbox,
        at: String,
    ) -> Result<(), SandboxStoreError> {
        self.commit_lifecycle_phase(
            &current,
            next,
            Vec::new(),
            SandboxLifecycleAgentScope::Touched,
            at,
            Vec::new(),
        )
        .await
    }

    pub(in crate::sandbox::worker) async fn handle_lifecycle_failure(
        &self,
        sandbox: Sandbox,
        failure: WorkerFailure,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        self.handle_lifecycle_failure_after(sandbox, failure, now, self.config.retry_delay)
            .await
    }

    pub(super) async fn handle_lifecycle_failure_after(
        &self,
        sandbox: Sandbox,
        failure: WorkerFailure,
        now: SystemTime,
        retry_delay: Duration,
    ) -> Result<(), SandboxStoreError> {
        if failure.is_stale_fence() {
            return Err(SandboxStoreError::Conflict);
        }
        let stamp = rfc3339_at(now);
        let lease = sandbox
            .in_flight_operation()
            .filter(|lease| {
                lease.owner_member == self.config.holder && lease.phase == OpExecPhase::Executing
            })
            .ok_or(SandboxStoreError::Conflict)?;
        let mut next = sandbox.clone();
        let decision = self.retry_decision(&sandbox, &failure, retry_delay);
        let telemetry = if failure.is_retryable() {
            self.retry_telemetry(&sandbox, &failure, decision, now)
        } else {
            None
        };
        if failure.is_retryable() && !self.should_park_rotation(&sandbox, decision) {
            next.retry_lifecycle(
                rfc3339_at(now + decision.delay),
                &lease.owner_member,
                lease.op_fence,
                stamp.clone(),
            )
            .map_err(model_error)?;
        } else if lease.op_kind == MajorOpKind::UpdateSandboxImage
            && sandbox.admitted_runtime_update_target().is_some()
        {
            next.park_failed_runtime_update(failure.typed(), lease, stamp.clone())
                .map_err(model_error)?;
        } else {
            // Pause and Revive terminal settlement requires the fenced rollback
            // driver to prove the runtime outcome before publishing.
            return Err(SandboxStoreError::Unavailable(failure.detail().into()));
        }
        self.commit_lifecycle_phase(
            &sandbox,
            next,
            Vec::new(),
            SandboxLifecycleAgentScope::Touched,
            stamp,
            Vec::new(),
        )
        .await?;
        if let Some(telemetry) = telemetry {
            telemetry.published();
        }
        Ok(())
    }

    pub(super) fn should_park_rotation(
        &self,
        sandbox: &Sandbox,
        decision: layer2_core::sandbox::work_retry::WorkRetryDecision,
    ) -> bool {
        decision.parked
            && Self::is_image_rotation(sandbox)
            && sandbox.runtime_update_request().is_some_and(|request| {
                request.completed_at.is_none()
                    && sandbox.admitted_runtime_update_target()
                        == Some(request.target_version.as_str())
            })
    }

    pub(super) async fn lifecycle_state_matches(
        &self,
        expected: &Sandbox,
    ) -> Result<bool, SandboxStoreError> {
        Ok(
            SandboxStore::get_sandbox(self.dependencies.store.as_ref(), &expected.id)
                .await?
                .is_some_and(|stored| {
                    layer2_core::sandbox::store::sandbox_content_matches(Some(&stored), expected)
                }),
        )
    }
}

pub(super) fn lifecycle_lease<'a>(
    sandbox: &'a Sandbox,
    holder: &str,
) -> Result<&'a layer2_core::sandbox::SandboxWorkLease, SandboxStoreError> {
    sandbox
        .work
        .lease
        .as_ref()
        .filter(|lease| lease.holder == holder)
        .ok_or(SandboxStoreError::Conflict)
}

pub(super) fn model_error(error: layer2_core::sandbox::SandboxModelError) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}

/// Prepare every slot outcome before the parent, Agent logs, command
/// settlement, and exact tombstone acknowledgement commit together.
pub(in crate::sandbox) fn retained_reopen_agent_mutations(
    verified: &super::publish_active::VerifiedRetainedReopen,
    current_agents: &[layer2_core::sandbox::Agent],
    generation: u64,
    at: &str,
) -> std::result::Result<
    Vec<layer2_core::sandbox::store::SandboxLifecycleAgentMutation>,
    layer2_core::sandbox::store::SandboxStoreError,
> {
    use layer2_core::sandbox::store::{SandboxLifecycleAgentMutation, SandboxStoreError};
    use layer2_core::sandbox::{AgentLogKind, AgentStatus, TypedFailure};
    use layer3_adapter::wire::v4::AgentReopenOutcome;

    verified
        .outcomes()
        .iter()
        .map(|(position, outcome)| {
            let current = current_agents
                .iter()
                .find(|agent| agent.id == position.id)
                .filter(|agent| position.matches(agent))
                .ok_or(SandboxStoreError::Conflict)?;
            if current.status != AgentStatus::Paused
                || current.conversation.active_turn.is_some()
                || current.conversation.turn_timeout.is_some()
                || current
                    .conversation
                    .runtime_generation
                    .is_none_or(|previous| previous >= generation)
            {
                return Err(SandboxStoreError::Conflict);
            }

            let mut next = current.clone();
            let mut logs = Vec::with_capacity(2);
            match outcome {
                AgentReopenOutcome::Reopened(opened) => {
                    next.conversation.runtime_generation = Some(generation);
                    logs.push(AgentLogKind::ConversationOpened {
                        conversation_id: opened.conversation_id.0.to_string(),
                        runtime_generation: generation,
                    });
                    next.transition(AgentStatus::Ready, at.to_owned(), None)
                        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                }
                AgentReopenOutcome::AgentFault(fault) => {
                    // The failed slot keeps its original conversation and
                    // does not claim the replacement generation.
                    next.status = AgentStatus::Failed;
                    next.failure = Some(TypedFailure {
                        class: fault.code.clone(),
                        detail: fault.detail.clone(),
                    });
                    next.revision = next
                        .revision
                        .checked_add(1)
                        .ok_or(SandboxStoreError::Conflict)?;
                    next.updated_at = at.to_owned();
                }
            }
            logs.push(AgentLogKind::StatusChanged {
                from: current.status,
                to: next.status,
            });
            next.conversation.last_seq = next
                .conversation
                .last_seq
                .checked_add(logs.len() as u64)
                .ok_or(SandboxStoreError::SequenceConflict)?;
            next.validate_conversation()
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            Ok(SandboxLifecycleAgentMutation {
                expected_revision: current.revision,
                agent: next,
                logs,
            })
        })
        .collect()
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum RetainedEffectError {
    #[error("retained operation lost custody")]
    CustodyLost,
    #[error(transparent)]
    Adapter(#[from] AdapterError),
}

impl RetainedEffectError {
    pub(super) fn phase_b(self) -> PhaseBError {
        match self {
            Self::CustodyLost => PhaseBError::CustodyLost,
            Self::Adapter(error) => retained_phase_b_error(error),
        }
    }
}

pub(super) fn retained_phase_b_error(error: AdapterError) -> PhaseBError {
    match error {
        AdapterError::StaleFence { .. } => PhaseBError::CustodyLost,
        AdapterError::Unavailable(_)
        | AdapterError::InputAuthorityUnavailable(_)
        | AdapterError::NativeClaimNotReady(_) => {
            PhaseBError::RetryAfter(std::time::Duration::from_secs(1))
        }
        _ => PhaseBError::Fatal,
    }
}

#[cfg(test)]
pub(in crate::sandbox) use revive_fixture::NumberedReviveFixture;

#[cfg(test)]
mod revive_fixture {
    use super::*;
    use crate::sandbox::worker::fenced_timeout::{OperationContext, Outcome, QuiescenceTarget};
    use crate::sandbox::worker::support::material_matches;
    use crate::sandbox::worker_tests::harness::NumberedFixtureOperation;
    use layer2_core::sandbox::lifecycle::OpExecPhase;
    use layer2_core::sandbox::store::{
        InMemorySandboxStore, SandboxLifecycleExecutionStore, WorktreeStore,
    };
    use layer2_core::sandbox::{AgentStatus, WorktreeStatus};
    use layer3_adapter::wire::v4::RuntimeIdentity;
    use std::time::{Duration, SystemTime};

    use super::super::home_recovery::{
        fixture::{defer, FixtureClock, FixturePermitStore},
        retained_revive_batch,
    };
    use super::super::native_pause_revive::VerifiedReviveBatch;
    use super::super::reopen_owned::{ReopenAttempt, ReopenAuthority};

    pub(in crate::sandbox) struct NumberedReviveFixture;

    #[async_trait::async_trait]
    impl NumberedFixtureOperation for NumberedReviveFixture {
        fn target(&self, parent: &Sandbox) -> Result<(u64, QuiescenceTarget), SandboxStoreError> {
            let source = parent
                .retained_runtime_binding()
                .ok_or(SandboxStoreError::Conflict)?;
            Ok((
                parent.lifecycle.runtime_generation_high_water,
                QuiescenceTarget::Allocation {
                    allocation_id: source.runtime_id.clone(),
                    claim: None,
                    controller: None,
                },
            ))
        }

        async fn execute(
            &self,
            worker: &SandboxWorker,
            store: &InMemorySandboxStore,
            claim: &OperationContext,
            now: SystemTime,
        ) -> Result<Outcome, SandboxStoreError> {
            let clock = FixtureClock::new(now)?;
            let now_ms = clock.now_ms();
            if claim.lease.phase == OpExecPhase::FencingRollback {
                return Ok(Outcome::AwaitingQuiescence);
            }
            if now_ms >= claim.lease.deadline_at_ms {
                return defer(store, claim, clock.now_ms(), PhaseBError::Fatal);
            }
            let Some(parent) =
                store.read_numbered_sandbox_execution(&claim.sandbox_id, &claim.lease, now_ms)
            else {
                return Ok(Outcome::StaleFence);
            };
            let retry = || PhaseBError::RetryAfter(Duration::from_secs(1));
            if parent
                .lifecycle
                .home_restore
                .as_ref()
                .is_some_and(|restore| {
                    restore.receipt.is_none() || restore.operation_id == claim.lease.op_id
                })
            {
                return defer(store, claim, now_ms, retry());
            }
            let source = parent
                .retained_runtime_binding()
                .ok_or(SandboxStoreError::Conflict)?;
            let authority = parent
                .credential
                .current
                .as_ref()
                .ok_or(SandboxStoreError::Conflict)?;
            if parent.credential.pending.is_some() {
                return Err(SandboxStoreError::Conflict);
            }
            if worker
                .dependencies
                .credentials
                .require_lifecycle_restore(&parent)
                .await
                .is_err()
            {
                return defer(store, claim, clock.now_ms(), PhaseBError::Fatal);
            }
            let credential = match worker
                .dependencies
                .credentials
                .material(&parent.id, authority.generation)
                .await
            {
                Ok(Some(material)) if material_matches(&parent, authority, &material) => {
                    material.into_runtime_plan()
                }
                Ok(_) => return defer(store, claim, clock.now_ms(), PhaseBError::Fatal),
                Err(_) => return defer(store, claim, clock.now_ms(), retry()),
            };
            let agents = worker.lifecycle_agents(&parent).await?;
            let mut participants = Vec::new();
            for agent in agents
                .into_iter()
                .filter(|agent| agent.status == AgentStatus::Paused)
            {
                let worktree = WorktreeStore::get_worktree(store, &agent.worktree_id)
                    .await?
                    .ok_or(SandboxStoreError::NotFound)?;
                if worktree.status != WorktreeStatus::Ready
                    || agent.validate_prerequisites(&worktree).is_err()
                {
                    return Err(SandboxStoreError::Corrupt(
                        "restored agent worktree lineage is invalid".into(),
                    ));
                }
                participants.push((agent, worktree));
            }
            let cleanup = store.retired_runtime_cleanup_plan(&parent).await?;
            if !cleanup.agents.is_empty() || !cleanup.workspaces.is_empty() {
                return Err(SandboxStoreError::Conflict);
            }
            let funded_until = match worker.funding.ensure_coverage(&parent, clock.now()).await {
                Ok(funding) => funding,
                Err(_) => return defer(store, claim, clock.now_ms(), retry()),
            };
            let permits = FixturePermitStore {
                store,
                clock: &clock,
            };
            let (handle, observed) = match worker
                .resume_retained_sandbox_with(
                    &permits,
                    claim,
                    &parent,
                    &source.runtime_version,
                    claim.runtime_generation,
                    funded_until,
                )
                .await
            {
                Ok(observed) => observed,
                Err(error) => return defer(store, claim, clock.now_ms(), error.phase_b()),
            };
            let authority = ReopenAuthority {
                lease: &claim.lease,
                originating_fence: claim.lease.originating_fence(),
                owner_epoch: claim.owner_epoch,
                runtime: RuntimeIdentity {
                    sandbox_id: observed.sandbox_id.clone(),
                    generation: observed.generation,
                    home_identity: observed.home_identity,
                    boot_id: observed.boot_id,
                },
                attempt: ReopenAttempt::Revive,
                now_ms: clock.now_ms(),
            };
            let key = claim.keys().supervisor_operation_key("revive.reopen_batch");
            let batch = match retained_revive_batch(
                ReopenAuthority {
                    runtime: authority.runtime.clone(),
                    ..authority
                },
                &parent,
                &participants,
                Vec::new(),
                credential,
                key.as_str(),
            ) {
                Ok(batch) => batch,
                Err(error) => return defer(store, claim, clock.now_ms(), error),
            };
            let dispatch = batch
                .dispatch_identity(&handle)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            match store.numbered_revive_dispatch(
                &parent,
                &claim.lease,
                clock.now_ms(),
                &participants,
                &handle,
                &authority.runtime,
                &dispatch.payload_sha256,
            ) {
                Ok(()) => {}
                Err(SandboxStoreError::Conflict | SandboxStoreError::NotFound) => {
                    return Ok(Outcome::StaleFence)
                }
                Err(error) => return Err(error),
            }
            let dispatched = match batch
                .send(worker.dependencies.adapter.as_ref(), &handle, &dispatch)
                .await
            {
                Ok(receipt) => receipt,
                Err(error) => {
                    return defer(
                        store,
                        claim,
                        clock.now_ms(),
                        RetainedEffectError::from(error).phase_b(),
                    )
                }
            };
            let Some(current) = store.read_numbered_sandbox_execution(
                &claim.sandbox_id,
                &claim.lease,
                clock.now_ms(),
            ) else {
                return Ok(Outcome::StaleFence);
            };
            if current != parent {
                return Ok(Outcome::StaleFence);
            }
            let agents = worker.lifecycle_agents(&current).await?;
            let authority = ReopenAuthority {
                now_ms: clock.now_ms(),
                ..authority
            };
            let verified = dispatched
                .verify_publication(&authority, &handle, &agents)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            let mutation = VerifiedReviveBatch {
                sandbox: current,
                agents,
                runtime: authority.runtime,
                handle,
                renewed_credential: None,
                verified,
            }
            .prepare_publication(&layer2_core::rfc3339_at(clock.now()))?;
            match store.commit_sandbox_lifecycle(mutation).await {
                Ok(()) => Ok(Outcome::Published),
                Err(SandboxStoreError::Conflict | SandboxStoreError::NotFound) => {
                    Ok(Outcome::StaleFence)
                }
                Err(error) => Err(error),
            }
        }
    }
}
