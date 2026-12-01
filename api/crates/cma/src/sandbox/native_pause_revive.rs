//! Native retained-home effects for Pause and same-image Revive.

use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStore;
use layer2_core::sandbox::{
    Sandbox, SandboxCredentialAuthority, SandboxCredentialState, SandboxStatus,
};
use layer3_adapter::{
    AdapterError, Result, RuntimeAdoptionRequest, RuntimeHandle, RuntimeProvisionRequest,
    RuntimeStatus, RuntimeTransitionAction, RuntimeTransitionPermit,
};

use crate::sandbox::runtime_attachment::retained_runtime_request;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, PhaseBError,
};
use crate::store::MongoSandboxStore;

use super::SandboxWorker;

#[derive(Debug, thiserror::Error)]
pub(crate) enum RetainedEffectError {
    #[error("retained operation lost custody")]
    CustodyLost,
    #[error(transparent)]
    Adapter(#[from] AdapterError),
}

impl RetainedEffectError {
    fn phase_b(self) -> PhaseBError {
        match self {
            Self::CustodyLost => PhaseBError::CustodyLost,
            Self::Adapter(error) => retained_phase_b_error(error),
        }
    }
}

pub(in crate::sandbox) struct RetainedPauseReceipt {
    runtime: layer2_core::sandbox::RuntimeBinding,
    home_identity: String,
}

impl RetainedPauseReceipt {
    /// Prepare the paused aggregate from newly checked durable state and the
    /// exact provider suspension receipt. The caller publishes it under Op 6.
    pub(super) fn prepare_publication(
        self,
        current: &Sandbox,
        at: &str,
    ) -> std::result::Result<Sandbox, layer2_core::sandbox::store::SandboxStoreError> {
        use layer2_core::sandbox::store::SandboxStoreError;

        if current.status != SandboxStatus::Pausing
            || current.runtime.as_ref() != Some(&self.runtime)
            || current
                .retained_home_recovery()
                .is_none_or(|home| home.home_identity != self.home_identity)
            || layer2_core::seconds_from_rfc3339(at).is_none()
        {
            return Err(SandboxStoreError::Conflict);
        }
        let mut next = current.clone();
        next.lifecycle.suspended_runtime = next.runtime.take().map(Box::new);
        next.lifecycle.operation = None;
        next.transition(SandboxStatus::Paused, at.to_owned(), None)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        next.validate()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        Ok(next)
    }
}

pub(in crate::sandbox) struct RetainedReviveBatch {
    payload_sha256: String,
    credential: SandboxCredentialState,
    renewed_credential: Option<SandboxCredentialAuthority>,
    credential_custody: Option<(
        std::sync::Arc<crate::store::MongoSandboxCredentialStore>,
        SandboxCredentialAuthority,
    )>,
    dispatched: super::conversations::DispatchedRetainedReopen,
}

pub(in crate::sandbox) struct RetainedReviveRollback {
    operation: OperationContext,
    source: layer2_core::sandbox::RuntimeBinding,
    home_identity: String,
    suspended_generation: u64,
}

impl RetainedReviveRollback {
    pub(in crate::sandbox) fn quiescence_proof(
        &self,
        ctx: &OperationContext,
    ) -> Option<crate::sandbox::worker::fenced_timeout::QuiescenceProof> {
        use crate::sandbox::worker::fenced_timeout::{
            QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof, QuiescenceTarget,
        };

        let observed = &self.operation;
        if observed.sandbox_id != ctx.sandbox_id
            || observed.lease.op_id != ctx.lease.op_id
            || observed.lease.op_fence != ctx.lease.op_fence
            || observed.quiescence_target != ctx.quiescence_target
            || !matches!(ctx.quiescence_target, QuiescenceTarget::Allocation { .. })
        {
            return None;
        }
        QuiescenceProof::confirm(
            ctx,
            QuiescenceEvidence::Allocation {
                authority: QuiescenceAuthority {
                    action_key: observed.quiescence_key().to_string(),
                    runtime_generation: observed.runtime_generation,
                    owner_member: observed.lease.owner_member.clone(),
                    owner_epoch: observed.owner_epoch,
                },
                target: observed.quiescence_target.clone(),
                late_requests_fenced: true,
                inventory_complete: true,
                surviving_pods: 0,
            },
        )
    }

    pub(in crate::sandbox) async fn publish(
        self,
        store: &MongoSandboxStore,
        custody: &crate::store::MongoSandboxCredentialStore,
        ctx: &OperationContext,
        cause: crate::sandbox::worker::fenced_timeout::RollbackCause,
        at: &str,
    ) -> std::result::Result<Confirmed<()>, layer2_core::sandbox::store::SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::RollbackCause;
        use layer2_core::sandbox::agent_io::{CommandFailure, CommandFailureCode};
        use layer2_core::sandbox::store::SandboxStoreError;
        use sha2::{Digest, Sha256};

        let Some(proof) = self.quiescence_proof(ctx) else {
            return Ok(Confirmed::StaleFence);
        };
        let failure = CommandFailure {
            code: match cause {
                RollbackCause::Deadline => CommandFailureCode::SandboxReviveTimeout,
                RollbackCause::EffectRefused => CommandFailureCode::RuntimeUnavailable,
            },
            at: at.to_owned(),
        };
        let evidence = serde_json::to_vec(&(
            &self.source,
            &self.home_identity,
            self.suspended_generation,
            failure.code,
        ))
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let fingerprint = format!("{:x}", Sha256::digest(evidence));
        store
            .publish_rolled_back_revive(
                custody,
                ctx,
                proof,
                cause,
                failure,
                &fingerprint,
                |current| self.prepare_publication(current, at),
            )
            .await
    }

    fn prepare_publication(
        self,
        current: &Sandbox,
        at: &str,
    ) -> std::result::Result<Sandbox, layer2_core::sandbox::store::SandboxStoreError> {
        use layer2_core::sandbox::store::SandboxStoreError;

        let at_seconds =
            layer2_core::seconds_from_rfc3339(at).ok_or(SandboxStoreError::Conflict)?;
        if current.status != SandboxStatus::Reviving
            || current.runtime.is_some()
            || layer2_core::seconds_from_rfc3339(&current.updated_at)
                .is_none_or(|previous| previous > at_seconds)
            || current.lifecycle.suspended_runtime.as_deref() != Some(&self.source)
            || current
                .retained_home_recovery()
                .is_none_or(|home| home.home_identity != self.home_identity)
            || (self.source.provision_generation != Some(self.suspended_generation)
                && self.suspended_generation != self.operation.runtime_generation)
        {
            return Err(SandboxStoreError::Conflict);
        }
        let mut next = current.clone();
        if self.source.provision_generation != Some(self.suspended_generation) {
            let mut suspended = self.source;
            suspended.provision_generation = Some(self.suspended_generation);
            suspended.boot_id = None;
            next.lifecycle.suspended_runtime = Some(Box::new(suspended));
            if let Some(home) = next.lifecycle.home_recovery.as_mut() {
                home.source_generation = self.suspended_generation;
            }
        }
        next.lifecycle.operation = None;
        next.lifecycle.runtime_provision = None;
        next.hydrate_pending_followup_update(None)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        next.transition(SandboxStatus::Paused, at.to_owned(), None)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        next.validate()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        Ok(next)
    }
}

impl RetainedReviveBatch {
    pub(in crate::sandbox) async fn publish(
        self,
        store: &crate::store::MongoSandboxStore,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        now_ms: i64,
        at: &str,
    ) -> std::result::Result<
        crate::sandbox::worker::fenced_timeout::Confirmed<()>,
        layer2_core::sandbox::store::SandboxStoreError,
    > {
        use layer2_core::sandbox::store::SandboxStoreError;
        use sha2::{Digest, Sha256};

        let encoded = serde_json::to_vec(self.dispatched.receipt())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let result = format!("{:x}", Sha256::digest(encoded));
        store
            .publish_retained_revive(
                ctx,
                &self.payload_sha256,
                &result,
                self.credential_custody
                    .as_ref()
                    .map(|(custody, authority)| (custody.as_ref(), authority)),
                |current| {
                    if current.sandbox.credential != self.credential
                        || current.credential_renewal
                            != self
                                .renewed_credential
                                .as_ref()
                                .map(|authority| authority.generation)
                    {
                        return Err(SandboxStoreError::Conflict);
                    }
                    let authority = super::reopen_owned::ReopenAuthority {
                        lease: &current.lease,
                        originating_fence: ctx.lease.originating_fence(),
                        owner_epoch: ctx.owner_epoch,
                        runtime: current.receiver,
                        attempt: super::reopen_owned::ReopenAttempt::Revive,
                        now_ms,
                    };
                    let verified = self
                        .dispatched
                        .verify_publication(&authority, &current.runtime, &current.agents)
                        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                    let reopen = VerifiedReviveBatch {
                        sandbox: current.sandbox,
                        agents: current.agents,
                        runtime: authority.runtime,
                        handle: current.runtime,
                        renewed_credential: self.renewed_credential,
                        verified,
                    };
                    let mutation = reopen.prepare_publication(at)?;
                    Ok((mutation, reopen.verified.acknowledged_tombstones().to_vec()))
                },
            )
            .await
    }
}

pub(super) struct VerifiedReviveBatch {
    pub(super) sandbox: Sandbox,
    pub(super) agents: Vec<layer2_core::sandbox::Agent>,
    pub(super) runtime: layer3_adapter::wire::v4::RuntimeIdentity,
    pub(super) handle: RuntimeHandle,
    renewed_credential: Option<SandboxCredentialAuthority>,
    pub(super) verified: super::publish_active::VerifiedRetainedReopen,
}

impl SandboxWorker {
    pub(in crate::sandbox) async fn execute_retained_revive(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        managed: Option<&crate::sandbox::credential::ManagedSandboxCredentials>,
        custody: &std::sync::Arc<crate::store::MongoSandboxCredentialStore>,
    ) -> std::result::Result<RetainedReviveBatch, PhaseBError> {
        use std::time::{Duration, SystemTime};

        use layer3_adapter::wire::v4::{
            AgentProcessPlan, CredentialPlan, ReopenAgent, RuntimeIdentity,
        };
        use layer3_adapter::{AgentOpenRequest, ConversationId, RuntimeCredential};

        use super::reopen_owned::{ReopenAttempt, ReopenAuthority, RetainedReopenBatch};
        use crate::sandbox::runtime_mapping::runtime_options;
        use crate::sandbox::worker::support::material_matches;
        use crate::sandbox::{CredentialCustodyError, CredentialError, SandboxCredentialCustody};

        let retry = || PhaseBError::RetryAfter(Duration::from_secs(1));
        let inputs = store
            .read_retained_revive_inputs(ctx)
            .await
            .map_err(|_| retry())?
            .ok_or(PhaseBError::CustodyLost)?;
        let sandbox = &inputs.sandbox;
        let source = sandbox
            .lifecycle
            .suspended_runtime
            .as_ref()
            .ok_or(PhaseBError::Fatal)?;
        self.dependencies
            .credentials
            .require_lifecycle_restore(sandbox)
            .await
            .map_err(|_| PhaseBError::Fatal)?;
        let now_ms = store
            .sandbox_phases("reviving")
            .server_time_ms()
            .await
            .map_err(|_| retry())?;
        let now = u64::try_from(now_ms)
            .ok()
            .and_then(|ms| SystemTime::UNIX_EPOCH.checked_add(Duration::from_millis(ms)))
            .ok_or(PhaseBError::Fatal)?;
        let (material, renewed_credential) = if let Some(generation) = inputs.credential_renewal {
            let managed = managed.ok_or(PhaseBError::Fatal)?;
            let material = managed
                .issue_for_revive(store, custody, sandbox, ctx, generation, now)
                .await
                .map_err(|error| match error {
                    CredentialError::Uncertain | CredentialError::Unavailable(_) => retry(),
                    _ => PhaseBError::Fatal,
                })?;
            let authority = &material.authority;
            if authority.generation != generation
                || !material_matches(sandbox, authority, &material)
                || layer2_core::seconds_from_rfc3339(&authority.expires_at)
                    .zip(u64::try_from(ctx.lease.deadline_at_ms.div_euclid(1_000)).ok())
                    .is_none_or(|(expires, deadline)| expires <= deadline)
            {
                return Err(PhaseBError::Fatal);
            }
            let authority = authority.clone();
            (material, Some(authority))
        } else {
            let authority = sandbox
                .credential
                .current
                .as_ref()
                .filter(|_| sandbox.credential.pending.is_none())
                .ok_or(PhaseBError::Fatal)?;
            let material = custody
                .get(&sandbox.id, authority.generation)
                .await
                .map_err(|error| match error {
                    CredentialCustodyError::Unavailable(_) => retry(),
                    _ => PhaseBError::Fatal,
                })?
                .filter(|material| material_matches(sandbox, authority, material))
                .ok_or(PhaseBError::Fatal)?;
            (material, None)
        };
        let delivered_authority = material.authority.clone();
        let credential = CredentialPlan {
            value: RuntimeCredential::new(material.value.expose()),
            custody_generation: Some(material.authority.generation),
            github_route: material.github_route,
        };
        let funded_until = self
            .funding
            .ensure_coverage(sandbox, now)
            .await
            .map_err(|_| retry())?;
        let (handle, observed) = self
            .resume_retained_sandbox(
                store,
                ctx,
                sandbox,
                &source.runtime_version,
                ctx.runtime_generation,
                funded_until,
            )
            .await
            .map_err(RetainedEffectError::phase_b)?;
        let mut slots = Vec::with_capacity(inputs.slots.len());
        for (agent, worktree) in &inputs.slots {
            let options = runtime_options(agent, sandbox, worktree);
            let conversation = ConversationId::new(
                agent
                    .conversation
                    .conversation_id
                    .as_deref()
                    .ok_or(PhaseBError::Fatal)?,
            );
            let key = ctx.keys().supervisor_operation_key("revive.reopen_batch");
            let open = AgentOpenRequest::new(key.as_str(), options, Some(conversation.clone()));
            let launch =
                layer3_adapter::codex::render_launch(&open).map_err(retained_phase_b_error)?;
            slots.push((
                agent,
                ReopenAgent {
                    agent_id: open.options.slot,
                    conversation_id: conversation,
                    cwd: open.options.working_directory,
                    home: open.options.home_directory,
                    launch: AgentProcessPlan {
                        program: launch.program,
                        args: launch.args,
                        env: launch.env,
                    },
                },
            ));
        }
        let batch = RetainedReopenBatch::new(
            ReopenAuthority {
                lease: &inputs.lease,
                originating_fence: ctx.lease.originating_fence(),
                owner_epoch: ctx.owner_epoch,
                runtime: RuntimeIdentity {
                    sandbox_id: observed.sandbox_id.clone(),
                    generation: observed.generation,
                    home_identity: observed.home_identity.clone(),
                    boot_id: observed.boot_id.clone(),
                },
                attempt: ReopenAttempt::Revive,
                now_ms,
            },
            credential,
            inputs.tombstones,
            slots,
        )
        .map_err(retained_phase_b_error)?;
        let mut dispatched = self
            .dispatch_admitted_reopen(store, ctx, sandbox, &handle, &observed, batch)
            .await
            .map_err(RetainedEffectError::phase_b)?;
        dispatched.renewed_credential = renewed_credential;
        dispatched.credential_custody = Some((custody.clone(), delivered_authority));
        Ok(dispatched)
    }

    pub(in crate::sandbox) async fn execute_retained_pause(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
    ) -> std::result::Result<RetainedPauseReceipt, PhaseBError> {
        use std::time::Duration;

        let wait = || PhaseBError::RetryAfter(Duration::from_secs(1));
        let sandbox = store
            .get_sandbox(&ctx.sandbox_id)
            .await
            .map_err(|_| wait())?
            .ok_or(PhaseBError::CustodyLost)?;
        let receipt = self
            .suspend_admitted_sandbox(store, &sandbox, ctx)
            .await
            .map_err(RetainedEffectError::phase_b)?;
        self.funding
            .settle(&sandbox, std::time::SystemTime::now())
            .await
            .map_err(|_| wait())?;
        Ok(receipt)
    }

    async fn suspend_admitted_sandbox(
        &self,
        store: &MongoSandboxStore,
        sandbox: &Sandbox,
        ctx: &OperationContext,
    ) -> std::result::Result<RetainedPauseReceipt, RetainedEffectError> {
        if ctx.resource != OperationResource::Sandbox
            || ctx.sandbox_id != sandbox.id
            || ctx.lease.op_kind != MajorOpKind::PauseSandbox
            || ctx.lease.phase != OpExecPhase::Executing
            || sandbox.status != SandboxStatus::Pausing
        {
            return Err(RetainedEffectError::CustodyLost);
        }
        let runtime = sandbox
            .runtime
            .as_ref()
            .ok_or_else(|| AdapterError::Rejected("Op 6 runtime binding is absent".into()))?;
        let home = sandbox
            .retained_home_recovery()
            .ok_or_else(|| AdapterError::Rejected("Op 6 retained home is absent".into()))?;
        home.validate_for(sandbox)
            .map_err(|error| AdapterError::Rejected(error.to_string()))?;
        if runtime.provision_generation != Some(ctx.runtime_generation) {
            return Err(RetainedEffectError::CustodyLost);
        }
        let adoption = retained_runtime_request(sandbox, runtime, &self.config.deployment_id)?;
        let permit = self
            .retained_transition_permit(
                store,
                ctx,
                sandbox,
                &adoption,
                layer3_adapter::RuntimeTransitionAction::Suspend,
                "pause.suspend",
            )
            .await?;
        let agents = self
            .lifecycle_agents(sandbox)
            .await
            .map_err(|error| AdapterError::Unavailable(error.to_string()))?;
        for agent in agents
            .iter()
            .filter(|agent| agent.status == layer2_core::sandbox::AgentStatus::Paused)
        {
            self.dependencies.registry.fence(
                &agent.id,
                agent.conversation.runtime_generation,
                agent.work.next_fence,
            );
        }
        self.dependencies
            .adapter
            .suspend_runtime_with_permit(&adoption, &permit)
            .await?;
        self.dependencies
            .adapter
            .verify_suspended_runtime(&adoption)
            .await?;
        tracing::info!(
            sandbox_id = %sandbox.id,
            operation_id = %ctx.lease.op_id,
            fence = ctx.lease.op_fence,
            generation = adoption.generation,
            home_identity = %home.home_identity,
            deadline_at_ms = ctx.lease.deadline_at_ms,
            "Pause confirmed provider compute absence"
        );
        Ok(RetainedPauseReceipt {
            runtime: runtime.clone(),
            home_identity: home.home_identity.clone(),
        })
    }

    pub(in crate::sandbox) async fn publish_admitted_pause(
        &self,
        store: &crate::store::MongoSandboxStore,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        receipt: RetainedPauseReceipt,
        at: &str,
    ) -> std::result::Result<
        crate::sandbox::worker::fenced_timeout::Confirmed<()>,
        layer2_core::sandbox::store::SandboxStoreError,
    > {
        use layer2_core::sandbox::store::SandboxStoreError;
        use sha2::{Digest, Sha256};

        let evidence = serde_json::to_vec(&(&receipt.runtime, &receipt.home_identity))
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let proof_sha256 = format!("{:x}", Sha256::digest(evidence));
        let outcome = store
            .publish_retained_pause(ctx, &proof_sha256, |current| {
                receipt.prepare_publication(current, at)
            })
            .await?;
        if matches!(outcome, Confirmed::Applied(()) | Confirmed::Replayed(())) {
            tracing::info!(
                sandbox_id = %ctx.sandbox_id,
                operation_id = %ctx.lease.op_id,
                fence = ctx.lease.op_fence,
                receipt_sha256 = %proof_sha256,
                "Pause publication confirmed"
            );
        }
        Ok(outcome)
    }

    /// Op 6 can restore Active only after the DB closes dispatch and the
    /// provider confirms the original boot can still serve.
    pub(in crate::sandbox) async fn fence_retained_pause_for_cancellation(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        sandbox: &Sandbox,
    ) -> Result<Option<crate::sandbox::worker::fenced_timeout::QuiescenceProof>> {
        use crate::sandbox::worker::fenced_timeout::{
            QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof,
        };

        if ctx.resource != OperationResource::Sandbox
            || ctx.sandbox_id != sandbox.id
            || ctx.lease.op_kind != MajorOpKind::PauseSandbox
            || ctx.lease.phase != OpExecPhase::FencingRollback
            || sandbox.status != SandboxStatus::Pausing
        {
            return Ok(None);
        }
        let binding = sandbox
            .runtime
            .as_ref()
            .filter(|runtime| runtime.provision_generation == Some(ctx.runtime_generation))
            .ok_or_else(|| AdapterError::Rejected("Op 6 original runtime changed".into()))?;
        let request = retained_runtime_request(sandbox, binding, &self.config.deployment_id)?;
        let adapter = self.dependencies.adapter.as_ref();
        match store
            .retained_transition_permit(ctx, sandbox, None)
            .await
            .map_err(|error| AdapterError::Unavailable(error.to_string()))?
        {
            Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit)) => {
                adapter.fence_runtime_transition(&request, &permit).await?;
            }
            Confirmed::Applied(None) | Confirmed::Replayed(None) => {}
            Confirmed::StaleFence | Confirmed::Superseded => return Ok(None),
        }
        let (handle, status) = crate::sandbox::runtime_attachment::inspect_bound_runtime(
            adapter,
            sandbox,
            &self.config.deployment_id,
        )
        .await?;
        let Some(status) = status.filter(|status| {
            status.installation_ready && status.credential_ready && !status.restore_pending
        }) else {
            return Ok(None);
        };
        Ok(QuiescenceProof::confirm(
            ctx,
            QuiescenceEvidence::RetainedRuntime {
                authority: QuiescenceAuthority {
                    action_key: ctx.quiescence_key().to_string(),
                    runtime_generation: status.generation,
                    owner_member: ctx.lease.owner_member.clone(),
                    owner_epoch: ctx.owner_epoch,
                },
                runtime_id: handle.0,
                boot_id: status.boot_id,
                home_identity: status.home_identity,
                suspend_dispatch_closed: true,
                original_runtime_ready: true,
            },
        ))
    }

    pub(in crate::sandbox) async fn publish_cancelled_retained_pause(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        proof: crate::sandbox::worker::fenced_timeout::QuiescenceProof,
        cause: crate::sandbox::worker::fenced_timeout::RollbackCause,
        at: &str,
    ) -> std::result::Result<Confirmed<()>, layer2_core::sandbox::store::SandboxStoreError> {
        store
            .publish_retained_pause_cancellation(ctx, proof, cause, at, |current| {
                cancelled_pause_snapshot(current, ctx, at)
            })
            .await
    }

    /// The dispatcher supplies the image and generation from the fenced
    /// admission document. Return the observed boot for the reopen batch.
    #[allow(dead_code, reason = "B1 wires the scoped Op 7 effects at cutover")]
    pub(crate) async fn resume_retained_sandbox(
        &self,
        store: &crate::store::MongoSandboxStore,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        sandbox: &Sandbox,
        admitted_image: &str,
        generation: u64,
        funded_until: Option<u64>,
    ) -> std::result::Result<(RuntimeHandle, RuntimeStatus), RetainedEffectError> {
        if sandbox.status != SandboxStatus::Reviving
            || ctx.sandbox_id != sandbox.id
            || ctx.runtime_generation != generation
            || sandbox.runtime.is_some()
            || generation != sandbox.lifecycle.runtime_generation_high_water
        {
            return Err(RetainedEffectError::CustodyLost);
        }
        let binding = sandbox
            .lifecycle
            .suspended_runtime
            .as_deref()
            .filter(|binding| binding.runtime_version == admitted_image)
            .ok_or_else(|| AdapterError::Rejected("Op 7 retained image changed".into()))?;
        let home = sandbox
            .retained_home_recovery()
            .ok_or_else(|| AdapterError::Rejected("Op 7 retained home is absent".into()))?;
        home.validate_for(sandbox)
            .map_err(|error| AdapterError::Rejected(error.to_string()))?;
        if admitted_image.is_empty() || generation <= home.source_generation {
            return Err(AdapterError::Rejected("Op 7 admission changed".into()).into());
        }

        let previous = retained_runtime_request(sandbox, binding, &self.config.deployment_id)?;
        if previous.spec.runtime_image.as_deref() != Some(admitted_image) {
            return Err(AdapterError::Rejected("Op 7 adoption image changed".into()).into());
        }
        let mut successor = RuntimeProvisionRequest::new(
            generation,
            retained_revive_successor(sandbox, &previous, generation).spec,
        );
        successor.funded_until = funded_until;
        let adapter = &self.dependencies.adapter;
        let permit = self
            .retained_transition_permit(
                store,
                ctx,
                sandbox,
                &previous,
                layer3_adapter::RuntimeTransitionAction::Resume,
                "revive.resume",
            )
            .await?;
        let handle = adapter
            .resume_runtime_with_permit(&previous, &successor, &permit)
            .await?;
        if handle != previous.handle {
            return Err(
                AdapterError::Rejected("Op 7 changed the retained runtime handle".into()).into(),
            );
        }
        let status = adapter.runtime_status(&handle).await?;
        status.validate_for(&layer3_adapter::RuntimeStatusRequest {
            sandbox_id: sandbox.id.to_string(),
            generation,
            home_identity: home.home_identity.clone(),
        })?;
        if !status.installation_ready
            || status.restore_pending
            || binding.boot_id.as_ref() == Some(&status.boot_id)
        {
            return Err(AdapterError::Rejected(
                "Op 7 successor boot did not confirm the retained home".into(),
            )
            .into());
        }
        tracing::info!(
            sandbox_id = %sandbox.id,
            operation_id = %ctx.lease.op_id,
            fence = ctx.lease.op_fence,
            generation,
            image = %admitted_image,
            boot_id = %status.boot_id,
            home_identity = %status.home_identity,
            deadline_at_ms = ctx.lease.deadline_at_ms,
            "Revive confirmed the retained image and successor boot"
        );
        Ok((handle, status))
    }

    async fn retained_transition_permit(
        &self,
        store: &crate::store::MongoSandboxStore,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        sandbox: &Sandbox,
        adoption: &layer3_adapter::RuntimeAdoptionRequest,
        action: layer3_adapter::RuntimeTransitionAction,
        effect: &str,
    ) -> std::result::Result<layer3_adapter::RuntimeTransitionPermit, RetainedEffectError> {
        use crate::sandbox::worker::fenced_timeout::Confirmed;
        let unavailable = |error: layer2_core::sandbox::store::SandboxStoreError| {
            AdapterError::Unavailable(error.to_string())
        };
        match store
            .retained_transition_permit(ctx, sandbox, None)
            .await
            .map_err(unavailable)?
        {
            Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit)) => {
                return Ok(permit);
            }
            Confirmed::Applied(None) | Confirmed::Replayed(None) => {}
            Confirmed::StaleFence | Confirmed::Superseded => {
                return Err(RetainedEffectError::CustodyLost);
            }
        }
        let key = ctx.keys().supervisor_operation_key(effect);
        let proposed = self
            .dependencies
            .adapter
            .prepare_runtime_transition(adoption, key.as_str(), action)
            .await?;
        match store
            .retained_transition_permit(ctx, sandbox, Some(&proposed))
            .await
            .map_err(unavailable)?
        {
            Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit)) => Ok(permit),
            Confirmed::StaleFence | Confirmed::Superseded => Err(RetainedEffectError::CustodyLost),
            Confirmed::Applied(None) | Confirmed::Replayed(None) => Err(AdapterError::Rejected(
                "retained transition permit is absent after reservation".into(),
            )
            .into()),
        }
    }

    /// Fence the original resume and confirm that the exact retained
    /// predecessor or attempted successor has no surviving compute.
    pub(in crate::sandbox) async fn fence_retained_revive_for_rollback(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        sandbox: &Sandbox,
    ) -> Result<Option<RetainedReviveRollback>> {
        if ctx.resource != OperationResource::Sandbox
            || ctx.sandbox_id != sandbox.id
            || ctx.lease.op_kind != MajorOpKind::ReviveSandbox
            || ctx.lease.phase != OpExecPhase::FencingRollback
            || sandbox.status != SandboxStatus::Reviving
            || ctx.runtime_generation != sandbox.lifecycle.runtime_generation_high_water
        {
            return Ok(None);
        }
        let binding = sandbox
            .lifecycle
            .suspended_runtime
            .as_deref()
            .ok_or_else(|| AdapterError::Rejected("Op 7 retained runtime is absent".into()))?;
        let home = sandbox
            .retained_home_recovery()
            .ok_or_else(|| AdapterError::Rejected("Op 7 retained home is absent".into()))?;
        let proved = |suspended_generation| {
            tracing::info!(
                sandbox_id = %sandbox.id,
                operation_id = %ctx.lease.op_id,
                fence = ctx.lease.op_fence,
                suspended_generation,
                home_identity = %home.home_identity,
                "Revive rollback confirmed provider compute absence"
            );
            Some(RetainedReviveRollback {
                operation: ctx.clone(),
                source: binding.clone(),
                home_identity: home.home_identity.clone(),
                suspended_generation,
            })
        };
        let source = retained_runtime_request(sandbox, binding, &self.config.deployment_id)?;
        let adapter = self.dependencies.adapter.as_ref();
        match store
            .retained_transition_permit(ctx, sandbox, None)
            .await
            .map_err(|error| AdapterError::Unavailable(error.to_string()))?
        {
            Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit)) => {
                adapter.fence_runtime_transition(&source, &permit).await?;
            }
            Confirmed::Applied(None) | Confirmed::Replayed(None) => {
                adapter.verify_suspended_runtime(&source).await?;
                return Ok(proved(source.generation));
            }
            Confirmed::StaleFence | Confirmed::Superseded => return Ok(None),
        }
        if adapter.verify_suspended_runtime(&source).await.is_ok() {
            return Ok(proved(source.generation));
        }

        let attempted = retained_revive_successor(sandbox, &source, ctx.runtime_generation);
        if adapter.verify_suspended_runtime(&attempted).await.is_err() {
            let Some(permit) = self
                .retained_revive_rollback_permit(store, ctx, sandbox, &attempted)
                .await?
            else {
                return Ok(None);
            };
            adapter
                .suspend_runtime_with_permit(&attempted, &permit)
                .await?;
            adapter.verify_suspended_runtime(&attempted).await?;
        }
        Ok(proved(attempted.generation))
    }

    async fn retained_revive_rollback_permit(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        sandbox: &Sandbox,
        attempted: &RuntimeAdoptionRequest,
    ) -> Result<Option<RuntimeTransitionPermit>> {
        let unavailable = |error: layer2_core::sandbox::store::SandboxStoreError| {
            AdapterError::Unavailable(error.to_string())
        };
        match store
            .retained_revive_rollback_permit(ctx, sandbox, None)
            .await
            .map_err(unavailable)?
        {
            Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit)) => {
                return Ok(Some(permit));
            }
            Confirmed::Applied(None) | Confirmed::Replayed(None) => {}
            Confirmed::StaleFence | Confirmed::Superseded => return Ok(None),
        }
        let key = ctx
            .keys()
            .supervisor_operation_key("revive.rollback_suspend");
        let proposed = self
            .dependencies
            .adapter
            .prepare_runtime_transition(attempted, key.as_str(), RuntimeTransitionAction::Suspend)
            .await?;
        match store
            .retained_revive_rollback_permit(ctx, sandbox, Some(&proposed))
            .await
            .map_err(unavailable)?
        {
            Confirmed::Applied(permit) | Confirmed::Replayed(permit) => Ok(permit),
            Confirmed::StaleFence | Confirmed::Superseded => Ok(None),
        }
    }

    #[cfg(test)]
    pub(in crate::sandbox) async fn dispatch_retained_reopen(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        sandbox: &Sandbox,
        runtime: &RuntimeHandle,
        observed: &RuntimeStatus,
        batch: super::reopen_owned::RetainedReopenBatch,
    ) -> Result<RetainedReviveBatch> {
        self.dispatch_admitted_reopen(store, ctx, sandbox, runtime, observed, batch)
            .await
            .map_err(|error| match error {
                RetainedEffectError::Adapter(error) => error,
                RetainedEffectError::CustodyLost => {
                    AdapterError::Rejected("Op 7 batch lost its admitted authority".into())
                }
            })
    }

    /// Batch effects begin only after the exact boot and payload are durable.
    /// Drop the Mongo session before making the receiver call.
    async fn dispatch_admitted_reopen(
        &self,
        store: &crate::store::MongoSandboxStore,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        sandbox: &Sandbox,
        runtime: &RuntimeHandle,
        observed: &RuntimeStatus,
        batch: super::reopen_owned::RetainedReopenBatch,
    ) -> std::result::Result<RetainedReviveBatch, RetainedEffectError> {
        use crate::sandbox::worker::fenced_timeout::Confirmed;

        let dispatch = batch.dispatch_identity(runtime)?;
        match store
            .confirm_revive_batch_dispatch(
                ctx,
                sandbox,
                runtime,
                observed,
                &dispatch.payload_sha256,
                &batch.request().request.pending_dir_tombstones,
            )
            .await
            .map_err(|error| AdapterError::Unavailable(error.to_string()))?
        {
            Confirmed::Applied(()) | Confirmed::Replayed(()) => {
                let dispatched = batch
                    .send(self.dependencies.adapter.as_ref(), runtime, &dispatch)
                    .await?;
                Ok(RetainedReviveBatch {
                    payload_sha256: dispatch.payload_sha256,
                    credential: sandbox.credential.clone(),
                    renewed_credential: None,
                    credential_custody: None,
                    dispatched,
                })
            }
            Confirmed::StaleFence | Confirmed::Superseded => Err(RetainedEffectError::CustodyLost),
        }
    }
}

pub(in crate::sandbox) fn cancelled_pause_snapshot(
    current: &Sandbox,
    ctx: &OperationContext,
    at: &str,
) -> std::result::Result<Sandbox, layer2_core::sandbox::store::SandboxStoreError> {
    use crate::sandbox::worker::fenced_timeout::QuiescenceTarget;
    use layer2_core::sandbox::store::SandboxStoreError;

    let QuiescenceTarget::RetainedRuntime {
        runtime_id,
        boot_id,
        home_identity,
    } = &ctx.quiescence_target
    else {
        return Err(SandboxStoreError::Conflict);
    };
    let original = current
        .runtime
        .as_ref()
        .ok_or(SandboxStoreError::Conflict)?;
    if current.id != ctx.sandbox_id
        || current.status != SandboxStatus::Pausing
        || original.runtime_id != *runtime_id
        || original.boot_id.as_ref() != Some(boot_id)
        || original.provision_generation != Some(ctx.runtime_generation)
        || current
            .retained_home_recovery()
            .is_none_or(|home| home.home_identity != *home_identity)
        || layer2_core::seconds_from_rfc3339(at).is_none()
    {
        return Err(SandboxStoreError::Conflict);
    }
    let mut next = current.clone();
    next.lifecycle.operation = None;
    next.lifecycle.home_recovery = None;
    next.lifecycle.paused_notice = None;
    next.transition(SandboxStatus::Active, at.to_owned(), None)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    next.validate()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(next)
}

fn retained_phase_b_error(error: AdapterError) -> PhaseBError {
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

fn retained_revive_successor(
    sandbox: &Sandbox,
    source: &RuntimeAdoptionRequest,
    generation: u64,
) -> RuntimeAdoptionRequest {
    let mut successor = source.clone();
    successor.generation = generation;
    successor.spec.reaches = sandbox
        .credential
        .effective_reaches()
        .iter()
        .map(ToString::to_string)
        .collect();
    successor
}

impl VerifiedReviveBatch {
    pub(super) fn prepare_publication(
        &self,
        at: &str,
    ) -> std::result::Result<
        layer2_core::sandbox::store::SandboxLifecycleMutation,
        layer2_core::sandbox::store::SandboxStoreError,
    > {
        use layer2_core::sandbox::store::{
            SandboxLifecycleAgentScope, SandboxLifecycleMutation, SandboxMutationGuard,
            SandboxStoreError,
        };
        use layer2_core::sandbox::{RuntimeBinding, SandboxEventKind};

        let current = &self.sandbox;
        let source = current
            .lifecycle
            .suspended_runtime
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        if layer2_core::seconds_from_rfc3339(at).is_none()
            || current.status != SandboxStatus::Reviving
            || source.runtime_id != self.handle.0
            || current.lifecycle.runtime_generation_high_water != self.runtime.generation
            || current.credential.pending.is_some()
        {
            return Err(SandboxStoreError::Conflict);
        }
        let agents = retained_reopen_agent_mutations(
            &self.verified,
            &self.agents,
            self.runtime.generation,
            at,
        )?;
        let mut next = current.clone();
        next.runtime = Some(RuntimeBinding {
            boot_id: Some(self.runtime.boot_id.clone()),
            runtime_id: self.handle.0.clone(),
            runtime_version: source.runtime_version.clone(),
            provision_generation: Some(self.runtime.generation),
            bound_at: at.to_owned(),
        });
        next.lifecycle.suspended_runtime = None;
        next.lifecycle.home_recovery = None;
        next.lifecycle.operation = None;
        next.lifecycle.paused_notice = None;
        next.lifecycle.interruption = None;
        if let Some(authority) = &self.renewed_credential {
            if let Some(previous) = next.credential.current.take() {
                if previous.provider_key_id == authority.provider_key_id {
                    return Err(SandboxStoreError::Conflict);
                }
                next.credential
                    .queue_revoke(previous.provider_key_id, at.to_owned());
            }
            next.credential.key_generation = authority.generation;
            next.credential.current = Some(authority.clone());
        }
        next.credential.delivered = true;
        next.transition(SandboxStatus::Active, at.to_owned(), None)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        next.validate()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let mut events = vec![
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Reviving,
                to: SandboxStatus::Active,
            },
            SandboxEventKind::Revived,
        ];
        events.extend(
            agents
                .iter()
                .map(|change| SandboxEventKind::AgentStatusChanged {
                    agent_id: change.agent.id.clone(),
                    from: layer2_core::sandbox::AgentStatus::Paused,
                    to: change.agent.status,
                }),
        );
        Ok(SandboxLifecycleMutation {
            guard: SandboxMutationGuard::capture(current),
            sandbox: next,
            agents,
            agent_scope: SandboxLifecycleAgentScope::AllLive,
            appended_at: at.to_owned(),
            events,
        })
    }
}

/// Prepare every slot outcome before the parent, Agent logs, command
/// settlement, and exact tombstone acknowledgement commit together.
pub(super) fn retained_reopen_agent_mutations(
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
            match outcome {
                AgentReopenOutcome::Reopened(_) => {
                    next.conversation.runtime_generation = Some(generation);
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
            next.conversation.last_seq = next
                .conversation
                .last_seq
                .checked_add(1)
                .ok_or(SandboxStoreError::SequenceConflict)?;
            next.validate_conversation()
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            let log = AgentLogKind::StatusChanged {
                from: current.status,
                to: next.status,
            };
            Ok(SandboxLifecycleAgentMutation {
                expected_revision: current.revision,
                agent: next,
                logs: vec![log],
            })
        })
        .collect()
}
