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

    // formal: open — The Runner stages the exact retained rollback and sequences the original model calls. The CMA postimage witness and independent Runner qualification are pending.
    fn prepare_publication(
        self,
        current: &Sandbox,
        at: &str,
    ) -> Result<Sandbox, SandboxStoreError> {
        use cma_operation_runner::fenced_timeout::{
            revive_paused_plan::{prepare_revive_paused_plan, ReviveFollowup},
            revive_rules::{
                revive_rollback_publication, ReviveRollbackParent, ReviveRollbackSource,
            },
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
                home: home.map(|home| home.home_identity.as_str()),
            },
            ReviveRollbackSource {
                binding: revive_rollback_binding(&self.source),
                home: &self.home_identity,
                stopped_generation: self.suspended_generation,
                attempt_generation: self.operation.runtime_generation,
            },
            seconds_from_rfc3339(at),
        );
        let request = current.runtime_update_request().map(|request| ReviveFollowup {
            target: &request.target_version,
            requested_at: &request.requested_at,
            started_at: request.started_at.as_deref(),
            completed_at: request.completed_at.as_deref(),
            failed_at: request.failed_at.as_deref(),
        });
        prepare_revive_paused_plan(
            publication,
            self.source,
            home.map(|home| home.source_generation),
            (current.pending_followup_update(), request),
            at,
            SandboxStoreError::Conflict,
            |changes| {
                let mut next = current.clone();
                if let Some(source) = changes.source {
                    next.lifecycle.suspended_runtime = Some(Box::new(source));
                }
                if let (Some(generation), Some(home)) =
                    (changes.home_generation, next.lifecycle.home_recovery.as_mut())
                {
                    home.source_generation = generation;
                }
                next.lifecycle.runtime_provision = changes.provision;
                if let (Some(failure), Some(request)) = (
                    changes.followup,
                    next.lifecycle
                        .runtime_update
                        .as_mut()
                        .and_then(|state| state.request.as_mut()),
                ) {
                    request.started_at = Some(failure.started_at.to_owned());
                    request.failure = Some(layer2_core::sandbox::TypedFailure {
                        class: failure.class.to_owned(),
                        detail: failure.detail.to_owned(),
                    });
                    request.failed_at = Some(failure.failed_at.to_owned());
                }
                next
            },
            |(mut next, pin)| {
                next.hydrate_pending_followup_update(pin).map_err(model_error)?;
                Ok(next)
            },
            |(mut next, status, at)| {
                next.transition(status, at.to_owned(), None).map_err(model_error)?;
                Ok(next)
            },
            |next| next.validate().map_err(model_error),
        )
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

// formal: blocked — Verify the complete material custody for the exact retained Sandbox and authority. | CredentialMaterial source and connection checks | revive_material_custody checks the original Sandbox, owner, source and authority and reaches each original observation only in the original order. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::worker_fixture::revive_branch_worker_stack::revive_replays_a_lost_batch_reply_once_on_two_mib_workers
fn revive_material_matches(
    sandbox: &Sandbox,
    authority: &SandboxCredentialAuthority,
    material: &crate::sandbox::credential::CredentialMaterial,
) -> bool {
    use cma_operation_runner::fenced_timeout::revive_execution_credentials::{
        revive_material_custody, ReviveMaterialCustody,
    };

    revive_material_custody(
        ReviveMaterialCustody {
            sandbox: material.sandbox_id.as_str(),
            owner: material.owner.as_str(),
            source: &material.source,
            authority: &material.authority,
        },
        ReviveMaterialCustody {
            sandbox: sandbox.id.as_str(),
            owner: sandbox.owner.as_str(),
            source: &sandbox.credential.source,
            authority,
        },
        |(stored, expected)| stored == expected,
        |()| material.matches_source(),
        |()| material.matches_connection(sandbox),
        |(stored, expected)| stored == expected,
    )
}

impl SandboxWorker {
    // formal: blocked — Carry exact issued or retained material through funding and Home before reserving the receiver. | Credential, MongoDB and provider awaits | qualify_revive_execution_credentials accepts the actual material under the original custody checks, and revive_funded_home carries the original funding and Home. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::worker_fixture::revive_branch_worker_stack::revive_replays_a_lost_batch_reply_once_on_two_mib_workers
    pub(in crate::sandbox) async fn execute_retained_revive(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        managed: Option<&ManagedSandboxCredentials>,
        custody: &Arc<MongoSandboxCredentialStore>,
    ) -> Result<RetainedReviveBatch, PhaseBError> {
        use std::time::{Duration, SystemTime};

        use cma_operation_runner::fenced_timeout::revive_rules::{
            revive_credential_input, ReviveCredentialInput,
        };
        use layer3_adapter::wire::v4::{AgentProcessPlan, CredentialPlan, ReopenAgent};
        use layer3_adapter::{AgentOpenRequest, ConversationId, RuntimeCredential};

        use crate::sandbox::runtime_mapping::runtime_options;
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
        use cma_operation_runner::fenced_timeout::revive_execution_credentials::{
            qualify_revive_execution_credentials, revive_funded_home, ReviveExecutionCredential,
            ReviveMaterialRead, RevivePreparationFailure,
        };

        let preparation_error = |error| match error {
            RevivePreparationFailure::Retry => retry(),
            RevivePreparationFailure::Fatal => PhaseBError::Fatal,
        };
        let observed = match revive_credential_input(
            inputs.credential_renewal,
            managed,
            sandbox.credential.current.as_ref(),
            sandbox.credential.pending.is_some(),
        ) {
            ReviveCredentialInput::Issue { manager, generation } => ReviveMaterialRead::Issued {
                generation,
                material: manager
                    .issue_for_revive(store, custody, sandbox, ctx, generation, now)
                    .await
                    .map_err(|error| match error {
                        CredentialError::Uncertain | CredentialError::Unavailable(_) => {
                            RevivePreparationFailure::Retry
                        }
                        _ => RevivePreparationFailure::Fatal,
                    }),
            },
            ReviveCredentialInput::Reuse(authority) => ReviveMaterialRead::Retained {
                authority,
                material: custody
                    .get(&sandbox.id, authority.generation)
                    .await
                    .map_err(|error| match error {
                        CredentialCustodyError::Unavailable(_) => RevivePreparationFailure::Retry,
                        _ => RevivePreparationFailure::Fatal,
                    }),
            },
            ReviveCredentialInput::Refuse => ReviveMaterialRead::Refused,
        };
        let ReviveExecutionCredential { material, renewed: renewed_credential } =
            qualify_revive_execution_credentials(
                observed,
                |(generation, material)| {
                    let authority = &material.authority;
                    cma_core_store::retained_provider_readback::rules::issued_revive_credential_matches(
                        generation,
                        authority.generation,
                        || revive_material_matches(sandbox, authority, material),
                        || layer2_core::seconds_from_rfc3339(&authority.expires_at),
                        ctx.lease.deadline_at_ms,
                    )
                    .then(|| authority.clone())
                },
                |(authority, material)| revive_material_matches(sandbox, authority, material),
            )
            .map_err(preparation_error)?;
        let delivered_authority = material.authority.clone();
        let credential = CredentialPlan {
            value: RuntimeCredential::new(material.value.expose()),
            custody_generation: Some(material.authority.generation),
            github_route: material.github_route,
        };
        let funding = self.funding.ensure_coverage(sandbox, now).await.map_err(|_| ());
        let (funded_until, home) =
            revive_funded_home(funding, |()| sandbox.retained_home_recovery())
                .map_err(preparation_error)?;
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
    // formal: blocked — Confirm the exact receiver and payload, settle removed Agents, and send the original batch. | MongoDB and receiver awaits | retained_reopen_admission requires the checked receiver and original payload, opens Stop only after durable dispatch confirmation, and opens Reopen only after Stop succeeds. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::worker_fixture::revive_branch_worker_stack::revive_after_offline_agent_delete_replays_lost_stop
    async fn dispatch_admitted_reopen(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        sandbox: &Sandbox,
        runtime: &RuntimeHandle,
        observed: &RuntimeStatus,
        batch: RetainedReopenBatch,
    ) -> Result<RetainedReviveBatch, RetainedEffectError> {
        use cma_operation_runner::fenced_timeout::revive_rules::{
            retained_reopen_admission, ReopenAdmission, ReopenAdmissionStep,
        };

        let route = retained_reopen_admission::<
            RuntimeIdentity,
            super::conversations::RetainedReopenDispatch,
            super::conversations::DispatchedRetainedReopen,
            RetainedEffectError,
        >;
        let receiver = match route(ReopenAdmission::Receiver(
            super::home_recovery::revive_receiver_identity(&batch, observed),
        )) {
            ReopenAdmissionStep::Encode(receiver) => receiver,
            ReopenAdmissionStep::Refused(error) => return Err(error),
            _ => unreachable!("the receiver was just checked"),
        };
        let dispatch = match route(ReopenAdmission::Payload(
            batch.dispatch_identity(runtime).map_err(RetainedEffectError::from),
        )) {
            ReopenAdmissionStep::Confirm(dispatch) => dispatch,
            ReopenAdmissionStep::Refused(error) => return Err(error),
            _ => unreachable!("the dispatch identity was just encoded"),
        };
        let confirmed = store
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
            })?;
        match route(ReopenAdmission::Durable(confirmed)) {
            ReopenAdmissionStep::Stop => {}
            ReopenAdmissionStep::Lost => return Err(RetainedEffectError::CustodyLost),
            _ => unreachable!("the durable confirmation was just read"),
        }
        let stopped = super::removed_agent_stops::stop_removed_agents(
            store,
            self.dependencies.adapter.as_ref(),
            self.lifecycle_renewal.get().map(std::sync::Arc::as_ref),
            ctx,
            runtime,
            &dispatch,
            &batch,
        )
        .await;
        match route(ReopenAdmission::Stopped(stopped)) {
            ReopenAdmissionStep::Send => {}
            ReopenAdmissionStep::Refused(error) => return Err(error),
            _ => unreachable!("the retained Stop just completed"),
        }
        let sent = self.send_confirmed_revive_batch(ctx, runtime, &receiver, batch, &dispatch).await?;
        let ReopenAdmissionStep::Complete(dispatched) = route(ReopenAdmission::Finished(Some(sent))) else {
            unreachable!("the original batch was just sent");
        };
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
    // formal: blocked — Compose the original Active parent, Agent mutations and ordered events. | Model postimages and Store mutation types | prepare_revive_active_plan passes the admitted image and live lease to the original parent mutation after Agent preparation, and uses the exact renewal and Agent results for events. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::worker_fixture::revive_branch_worker_stack::revive_replays_a_lost_batch_reply_once_on_two_mib_workers
    pub(super) fn prepare_publication(
        &self,
        at: &str,
    ) -> Result<SandboxLifecycleMutation, SandboxStoreError> {
        use cma_operation_runner::fenced_timeout::{
            revive_active_plan::{prepare_revive_active_plan, ReviveActivePlan},
            revive_rules::{revive_active_source, revive_publication_events, RevivePublicationEvent},
        };
        use layer2_core::sandbox::store::{SandboxLifecycleAgentScope, SandboxMutationGuard};
        use layer2_core::sandbox::SandboxEventKind;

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
        );
        let ReviveActivePlan { parent, agents, events } = prepare_revive_active_plan(
            image,
            SandboxStoreError::Conflict,
            |()| super::support::retained_reopen_agent_mutations(
                &self.verified,
                &self.agents,
                self.runtime.generation,
                at,
            ),
            |()| current.in_flight_operation(),
            |(image, lease)| self.prepare_active_parent(lease, image, at),
            |(agents, renewed_generation)| {
                let outcomes = agents
                    .iter()
                    .map(|change| (&change.agent.id, change.agent.status))
                    .collect::<Vec<_>>();
                revive_publication_events(renewed_generation, &outcomes)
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
                    .collect()
            },
        )?;
        Ok(SandboxLifecycleMutation {
            guard: SandboxMutationGuard::capture(current),
            sandbox: parent,
            agents,
            agent_scope: SandboxLifecycleAgentScope::AllLive,
            appended_at: at.to_owned(),
            events,
        })
    }

    // formal: blocked — Apply the original Revive parent and selected credential together. | Sandbox clone and claimed model mutation | revive_credential_publication retains the current key or installs the exact renewal and prior key debt. publish_same_image_revival checks the bound parent and applies the original Active model write. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::worker_fixture::revive_branch_worker_stack::revive_replays_a_lost_batch_reply_once_on_two_mib_workers
    fn prepare_active_parent(
        &self,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        image: &str,
        at: &str,
    ) -> Result<(Sandbox, Option<u64>), SandboxStoreError> {
        use cma_operation_runner::fenced_timeout::revive_rules::{
            revive_credential_publication, ReviveCredentialPublication,
        };
        use layer2_core::sandbox::{RuntimeBinding, SandboxRevokeDebt};

        let current = &self.sandbox;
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
        Ok((next, renewed_generation))
    }
}
