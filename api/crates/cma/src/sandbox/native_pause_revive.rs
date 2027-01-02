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

#[path = "native_pause_revive/revive_publication.rs"]
mod revive_publication;

#[cfg(test)]
#[path = "native_pause_revive/replay_fixture.rs"]
mod replay_fixture;

pub(in crate::sandbox) struct RetainedReviveBatch {
    owner_epoch: u64,
    payload_sha256: String,
    credential: SandboxCredentialState,
    renewed_credential: Option<SandboxCredentialAuthority>,
    credential_custody: Option<(Arc<MongoSandboxCredentialStore>, SandboxCredentialAuthority)>,
    dispatched: super::conversations::DispatchedRetainedReopen,
}

impl RetainedReviveRollback {
    // formal: blocked — Publish the rollback under the exact proof and cause. | MongoDB transaction and receipt serialization | revive_rollback_failure selects the original failure and gives missing quiescence priority. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::worker_fixture::revive_branch_worker_stack::revive_deadline_rollback_fails_the_wake_command_on_two_mib_workers
    pub(in crate::sandbox) async fn publish(
        self,
        store: &MongoSandboxStore,
        custody: &MongoSandboxCredentialStore,
        ctx: &OperationContext,
        cause: RollbackCause,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        use cma_operation_runner::fenced_timeout::revive_rules::revive_rollback_failure;
        use layer2_core::sandbox::agent_io::{CommandFailure, CommandFailureCode};
        use sha2::{Digest, Sha256};

        let Some((proof, code)) = revive_rollback_failure(
            self.quiescence_proof(ctx),
            cause,
            (CommandFailureCode::SandboxReviveTimeout, CommandFailureCode::RuntimeUnavailable),
            SandboxStoreError::Conflict,
        )? else {
            return Ok(Confirmed::StaleFence);
        };
        let failure = CommandFailure {
            code,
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

    // formal: open — The retained parent, stopped generation and event time are checked; the rollback Home, pending image and aggregate postimage need a complete rule.
    fn prepare_publication(
        self,
        current: &Sandbox,
        at: &str,
    ) -> Result<Sandbox, SandboxStoreError> {
        use cma_operation_runner::fenced_timeout::revive_rules::{
            revive_rollback_publication, ReviveRollbackParent, ReviveRollbackPublication,
            ReviveRollbackSource,
        };
        use layer2_core::seconds_from_rfc3339;

        let home = current.retained_home_recovery();
        let publication = revive_rollback_publication(
            ReviveRollbackParent {
                status: current.status,
                runtime_bound: current.runtime.is_some(),
                updated_at: seconds_from_rfc3339(&current.updated_at),
                binding: current
                    .lifecycle
                    .suspended_runtime
                    .as_deref()
                    .map(revive_rollback_binding),
                home: home.as_ref().map(|home| home.home_identity.as_str()),
            },
            ReviveRollbackSource {
                binding: revive_rollback_binding(&self.source),
                home: &self.home_identity,
                stopped_generation: self.suspended_generation,
                attempt_generation: self.operation.runtime_generation,
            },
            seconds_from_rfc3339(at),
        )
        .ok_or(SandboxStoreError::Conflict)?;
        let mut next = current.clone();
        if let ReviveRollbackPublication::AdvanceSource(generation) = publication {
            let mut suspended = self.source;
            suspended.provision_generation = Some(generation);
            suspended.boot_id = None;
            next.lifecycle.suspended_runtime = Some(Box::new(suspended));
            if let Some(home) = next.lifecycle.home_recovery.as_mut() {
                home.source_generation = generation;
            }
        }
        next.lifecycle.runtime_provision = None;
        next.fail_followup_runtime_update(
            layer2_core::sandbox::TypedFailure {
                class: "runtime_update_failed".into(),
                detail: "the runtime revive before image update did not complete".into(),
            },
            at.to_owned(),
        );
        next.hydrate_pending_followup_update(None)
            .map_err(model_error)?;
        next.transition(SandboxStatus::Paused, at.to_owned(), None)
            .map_err(model_error)?;
        next.validate().map_err(model_error)?;
        Ok(next)
    }
}

// formal: no decision — Project the five retained runtime binding fields for terminal comparison.
fn revive_rollback_binding(
    binding: &layer2_core::sandbox::RuntimeBinding,
) -> cma_operation_runner::fenced_timeout::revive_rules::ReviveRollbackBinding<'_> {
    cma_operation_runner::fenced_timeout::revive_rules::ReviveRollbackBinding {
        runtime_id: &binding.runtime_id,
        image: &binding.runtime_version,
        boot: binding.boot_id.as_deref(),
        generation: binding.provision_generation,
        bound_at: &binding.bound_at,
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
            .map_err(|error| match error {
                SandboxStoreError::RetainedRuntimeUnverified => {
                    PhaseBError::RetainedRuntimeUnverified
                }
                _ => retry(),
            })?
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
        let clock_started = tokio::time::Instant::now();
        let initial_now_ms = store
            .sandbox_phases("reviving")
            .server_time_ms()
            .await
            .map_err(|_| retry())?;
        let now = u64::try_from(initial_now_ms)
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
            if !cma_core_store::retained_provider_readback::rules::issued_revive_credential_matches(
                generation,
                authority.generation,
                || material_matches(sandbox, authority, &material),
                || layer2_core::seconds_from_rfc3339(&authority.expires_at),
                ctx.lease.deadline_at_ms,
            ) {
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
        let home = sandbox.retained_home_recovery().ok_or(PhaseBError::Fatal)?;
        let reservation = store
            .reserve_receiver_incarnation(
                ctx,
                crate::store::receiver_incarnation::ReceiverIncarnationTarget {
                    revision: sandbox.revision,
                    runtime_id: &source.runtime_id,
                    generation: ctx.runtime_generation,
                    home_identity: &home.home_identity,
                },
            )
            .await
            .map_err(super::support::retained_store_error)
            .map_err(RetainedEffectError::phase_b)?;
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
        let bound = crate::sandbox::receiver_incarnation::bind_verified_receiver(
            store,
            self.dependencies.adapter.as_ref(),
            ctx,
            &reservation,
            &handle,
            &observed,
        )
        .await
        .map_err(super::support::retained_store_error)
        .map_err(RetainedEffectError::phase_b)?;
        let ctx = &bound;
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
        let custody_lease = crate::sandbox::receiver_incarnation::verify_bound_revive_custody(
            store,
            ctx,
            &inputs.lease,
            initial_now_ms,
            clock_started,
        )
        .await
        .map_err(|_| retry())?
        .ok_or(PhaseBError::CustodyLost)?;
        let batch = RetainedReopenBatch::new(
            ReopenAuthority {
                lease: &custody_lease.lease,
                originating_fence: custody_lease.lease.originating_fence(),
                owner_epoch: ctx.owner_epoch,
                runtime: RuntimeIdentity {
                    sandbox_id: observed.sandbox_id.clone(),
                    generation: observed.generation,
                    home_identity: observed.home_identity.clone(),
                    boot_id: observed.boot_id.clone(),
                },
                attempt: ReopenAttempt::Revive,
                now_ms: custody_lease.now_ms,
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
    // formal: blocked — Confirm this batch's exact receiver and payload before sending the original batch. | MongoDB and receiver awaits | revive_payload_receiver_matches qualifies the receiver, serialization computes the original digest, and dispatch_revive_reopen sends only on confirmed custody. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::worker_fixture::revive_branch_worker_stack::revive_replays_a_lost_batch_reply_once_on_two_mib_workers
    async fn dispatch_admitted_reopen(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        sandbox: &Sandbox,
        runtime: &RuntimeHandle,
        observed: &RuntimeStatus,
        batch: RetainedReopenBatch,
    ) -> Result<RetainedReviveBatch, RetainedEffectError> {
        use cma_operation_runner::fenced_timeout::revive::dispatch_revive_reopen;

        let receiver = super::home_recovery::revive_receiver_identity(&batch, observed)?;
        let dispatch = batch.dispatch_identity(runtime)?;
        let dispatched = dispatch_revive_reopen(
            batch,
            async |batch: &RetainedReopenBatch| {
                store
                    .confirm_revive_batch_dispatch(
                        ctx,
                        sandbox,
                        runtime,
                        observed,
                        &dispatch.payload_sha256,
                        &batch.request().request.pending_dir_tombstones,
                    )
                    .await
                    .map_err(|error| {
                        RetainedEffectError::from(AdapterError::Unavailable(error.to_string()))
                    })
            },
            async |batch| {
                self.send_confirmed_revive_batch(ctx, runtime, &receiver, batch, &dispatch)
                    .await
            },
        )
        .await?
        .ok_or(RetainedEffectError::CustodyLost)?;
        Ok(RetainedReviveBatch {
            owner_epoch: ctx.owner_epoch,
            payload_sha256: dispatch.payload_sha256,
            credential: sandbox.credential.clone(),
            renewed_credential: None,
            credential_custody: None,
            dispatched,
        })
    }
}

impl VerifiedReviveBatch {
    pub(super) fn prepare_publication(
        &self,
        at: &str,
    ) -> Result<SandboxLifecycleMutation, SandboxStoreError> {
        use layer2_core::sandbox::store::{SandboxLifecycleAgentScope, SandboxMutationGuard};
        use layer2_core::sandbox::{RuntimeBinding, SandboxEventKind, SandboxRevokeDebt};
        use cma_operation_runner::fenced_timeout::revive_rules::{
            revive_active_source, revive_credential_publication, revive_publication_events,
            ReviveCredentialPublication, RevivePublicationEvent,
        };

        let current = &self.sandbox;
        let image = revive_active_source(
            current.status,
            current.lifecycle.suspended_runtime.as_deref().map(|binding| {
                (binding.runtime_id.as_str(), binding.runtime_version.as_str())
            }),
            self.handle.as_str(),
            (current.lifecycle.runtime_generation_high_water, self.runtime.generation),
            layer2_core::seconds_from_rfc3339(at),
            current.credential.pending.is_some(),
        )
        .ok_or(SandboxStoreError::Conflict)?;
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
            runtime_version: image.to_owned(),
            provision_generation: Some(self.runtime.generation),
            bound_at: at.to_owned(),
        };
        let mut next = current.clone();
        next.lifecycle.interruption = None;
        let queued_keys = current
            .credential
            .revoke_debt
            .iter()
            .map(|debt| debt.provider_key_id.as_str())
            .collect::<Vec<_>>();
        let renewed_generation = match revive_credential_publication(
            current.credential.current.as_ref().map(|authority| authority.provider_key_id.as_str()),
            self.renewed_credential.as_ref().map(|authority| (authority.provider_key_id.as_str(), authority)),
            &queued_keys,
        ) {
            ReviveCredentialPublication::Keep => None,
            ReviveCredentialPublication::Refuse => return Err(SandboxStoreError::Conflict),
            ReviveCredentialPublication::Install { authority, revoke } => {
                if let Some(previous) = revoke {
                    next.credential.revoke_debt.push(SandboxRevokeDebt {
                        provider_key_id: previous.to_owned(),
                        queued_at: at.to_owned(),
                    });
                }
                next.credential.key_generation = authority.generation;
                next.credential.current = Some(authority.clone());
                Some(authority.generation)
            }
        };
        next.credential.delivered = true;
        next.publish_same_image_revival(lease, binding, at.to_owned())
            .map_err(model_error)?;
        let outcomes = agents
            .iter()
            .map(|change| (&change.agent.id, change.agent.status))
            .collect::<Vec<_>>();
        let events = revive_publication_events(renewed_generation, &outcomes)
            .into_iter()
            .map(|event| match event {
                RevivePublicationEvent::BecameActive => SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Reviving,
                    to: SandboxStatus::Active,
                },
                RevivePublicationEvent::Revived => SandboxEventKind::Revived,
                RevivePublicationEvent::CredentialChanged(key_generation) => {
                    SandboxEventKind::CredentialChanged { key_generation }
                }
                RevivePublicationEvent::AgentStatusChanged(agent_id, to) => {
                    SandboxEventKind::AgentStatusChanged {
                        agent_id: agent_id.clone(),
                        from: layer2_core::sandbox::AgentStatus::Paused,
                        to,
                    }
                }
            })
            .collect();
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
