//! Native retained-home effects for same-image Revive.

use layer2_core::sandbox::store::{SandboxLifecycleMutation, SandboxStoreError};
use layer2_core::sandbox::{
    Sandbox, SandboxCredentialAuthority, SandboxCredentialState, SandboxStatus,
};
use layer3_adapter::wire::v4::RuntimeIdentity;
use layer3_adapter::{AdapterError, RuntimeHandle, RuntimeStatus};
use std::sync::Arc;

use super::reopen_owned::{ReopenAttempt, ReopenAuthority, RetainedReopenBatch};
use super::support::{model_error, retained_phase_b_error, RetainedEffectError};
use super::SandboxWorker;
use crate::sandbox::credential::ManagedSandboxCredentials;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, PhaseBError, RollbackCause,
};
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};

#[cfg(test)]
pub(in crate::sandbox) use super::pause::cancelled_pause_snapshot;
pub(in crate::sandbox) use super::pause::RetainedPauseReceipt;
pub(in crate::sandbox) use super::unpublished_recovery::RetainedReviveRollback;

pub(in crate::sandbox) struct RetainedReviveBatch {
    payload_sha256: String,
    credential: SandboxCredentialState,
    renewed_credential: Option<SandboxCredentialAuthority>,
    credential_custody: Option<(Arc<MongoSandboxCredentialStore>, SandboxCredentialAuthority)>,
    dispatched: super::conversations::DispatchedRetainedReopen,
}

impl RetainedReviveRollback {
    pub(in crate::sandbox) async fn publish(
        self,
        store: &MongoSandboxStore,
        custody: &MongoSandboxCredentialStore,
        ctx: &OperationContext,
        cause: RollbackCause,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        use layer2_core::sandbox::agent_io::{CommandFailure, CommandFailureCode};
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
                (proof, cause),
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
    ) -> Result<Sandbox, SandboxStoreError> {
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
        next.lifecycle.runtime_provision = None;
        next.hydrate_pending_followup_update(None)
            .map_err(model_error)?;
        next.transition(SandboxStatus::Paused, at.to_owned(), None)
            .map_err(model_error)?;
        next.validate().map_err(model_error)?;
        Ok(next)
    }
}

impl RetainedReviveBatch {
    pub(in crate::sandbox) async fn publish(
        self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        now_ms: i64,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        use sha2::{Digest, Sha256};

        let encoded = serde_json::to_vec(self.dispatched.receipt())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let result = format!("{:x}", Sha256::digest(encoded));
        // A replayed publication does not rebuild the mutation, so it checks
        // the committed row for a retained follow-up instead.
        let mut followup = None;
        let published = store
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
                    let authority = ReopenAuthority {
                        lease: &current.lease,
                        originating_fence: ctx.lease.originating_fence(),
                        owner_epoch: ctx.owner_epoch,
                        runtime: current.receiver,
                        attempt: ReopenAttempt::Revive,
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
                    followup = Some(mutation.sandbox.pending_followup_update().is_some());
                    let attachments = reopen
                        .agents
                        .iter()
                        .filter_map(|agent| {
                            let prior_stream = current.output_streams.get(&agent.id).copied();
                            reopen
                                .verified
                                .attachment_identity(&agent.id, prior_stream)
                                .map(|identity| (agent.id.clone(), identity))
                        })
                        .collect();
                    Ok((
                        mutation,
                        reopen.verified.acknowledged_tombstones().to_vec(),
                        attachments,
                    ))
                },
            )
            .await?;
        if matches!(published, Confirmed::Applied(()) | Confirmed::Replayed(()))
            && followup != Some(false)
        {
            continue_image_update(store, ctx).await;
        }
        Ok(published)
    }
}

/// Op 7 is committed. Admit its retained Op 8 target in a separate
/// transaction and wake the dispatcher. A deferred or failed attempt keeps the
/// target on the Active row, and the reconciler continues it.
async fn continue_image_update(store: &MongoSandboxStore, ctx: &OperationContext) {
    if let Err(error) = store
        .continue_image_update_followup(&ctx.sandbox_id, &ctx.lease.owner_member)
        .await
    {
        tracing::warn!(
            sandbox_id = %ctx.sandbox_id,
            revive_operation_id = %ctx.lease.op_id,
            error = %error,
            "image update follow-up admission failed; the reconciler continues it"
        );
    }
}

pub(super) struct VerifiedReviveBatch {
    pub(super) sandbox: Sandbox,
    pub(super) agents: Vec<layer2_core::sandbox::Agent>,
    pub(super) runtime: RuntimeIdentity,
    pub(super) handle: RuntimeHandle,
    renewed_credential: Option<SandboxCredentialAuthority>,
    pub(super) verified: super::publish_active::VerifiedRetainedReopen,
}

impl SandboxWorker {
    pub(in crate::sandbox) async fn execute_retained_revive(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        managed: Option<&ManagedSandboxCredentials>,
        custody: &Arc<MongoSandboxCredentialStore>,
    ) -> Result<RetainedReviveBatch, PhaseBError> {
        use std::time::{Duration, SystemTime};

        use layer3_adapter::wire::v4::{AgentProcessPlan, CredentialPlan, ReopenAgent};
        use layer3_adapter::{AgentOpenRequest, ConversationId, RuntimeCredential};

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
        if super::unpublished_recovery::retained_revive_has_restore_pin(sandbox, ctx) {
            return Err(retry());
        }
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
            let conversation = agent
                .conversation
                .conversation_id
                .as_deref()
                .ok_or(PhaseBError::Fatal)?;
            let key = ctx.keys().supervisor_operation_key("revive.reopen_batch");
            let open = AgentOpenRequest::new(key.as_str(), options, Some(conversation.to_owned()));
            let launch =
                layer3_adapter::codex::render_launch(&open).map_err(retained_phase_b_error)?;
            slots.push((
                agent,
                ReopenAgent {
                    agent_id: open.options.slot,
                    conversation_id: ConversationId::new(conversation),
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

    #[cfg(test)]
    pub(in crate::sandbox) async fn dispatch_retained_reopen(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        sandbox: &Sandbox,
        runtime: &RuntimeHandle,
        observed: &RuntimeStatus,
        batch: RetainedReopenBatch,
    ) -> layer3_adapter::Result<RetainedReviveBatch> {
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
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        sandbox: &Sandbox,
        runtime: &RuntimeHandle,
        observed: &RuntimeStatus,
        batch: RetainedReopenBatch,
    ) -> Result<RetainedReviveBatch, RetainedEffectError> {
        let receiver = super::home_recovery::revive_receiver_identity(&batch, observed)?;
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
                let dispatched = self
                    .send_confirmed_revive_batch(ctx, runtime, &receiver, batch, &dispatch)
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

impl VerifiedReviveBatch {
    pub(super) fn prepare_publication(
        &self,
        at: &str,
    ) -> Result<SandboxLifecycleMutation, SandboxStoreError> {
        use layer2_core::sandbox::store::{SandboxLifecycleAgentScope, SandboxMutationGuard};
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
        let agents = super::support::retained_reopen_agent_mutations(
            &self.verified,
            &self.agents,
            self.runtime.generation,
            at,
        )?;
        let lease = current
            .in_flight_operation()
            .ok_or(SandboxStoreError::Conflict)?;
        let binding = RuntimeBinding {
            boot_id: Some(self.runtime.boot_id.clone()),
            runtime_id: self.handle.0.clone(),
            runtime_version: source.runtime_version.clone(),
            provision_generation: Some(self.runtime.generation),
            bound_at: at.to_owned(),
        };
        let mut next = current.clone();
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
        next.publish_same_image_revival(lease, binding, at.to_owned())
            .map_err(model_error)?;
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
