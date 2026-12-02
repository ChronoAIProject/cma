use super::reopen_owned::{ReopenAuthority, RetainedReopenBatch};
use super::support::retained_phase_b_error;
use crate::sandbox::runtime_mapping::runtime_options;
use crate::sandbox::worker::fenced_timeout::PhaseBError;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, Sandbox, SandboxStatus, Worktree};
use layer3_adapter::wire::v4::{
    AgentProcessPlan, CredentialPlan, ReopenAgent, RetainedDirectoryTombstone,
};
use layer3_adapter::{
    AdapterError, RetainedStartupPolicyControl, RuntimeAdoptionRequest, RuntimeHandle,
    RuntimeProvisionRequest, RuntimeStatus, RuntimeStatusRequest, RuntimeTransitionPermit,
};
use layer3_adapter::{AgentOpenRequest, ConversationId};

use super::super::support::WorkerFailure;
use super::super::SandboxWorker;
use super::support::RetainedEffectError;
use crate::sandbox::runtime_attachment::retained_runtime_request;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::MongoSandboxStore;

#[async_trait::async_trait]
pub(super) trait RetainedTransitionPermitStore: Sync {
    async fn read_or_reserve(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError>;
}

#[async_trait::async_trait]
impl RetainedTransitionPermitStore for MongoSandboxStore {
    async fn read_or_reserve(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        self.retained_transition_permit(ctx, expected, proposed)
            .await
    }
}

impl SandboxWorker {
    pub(super) fn retained_startup_policy(
        &self,
    ) -> Result<&dyn RetainedStartupPolicyControl, WorkerFailure> {
        self.dependencies
            .adapter
            .retained_startup_policy()
            .ok_or_else(|| {
                WorkerFailure::retryable("retained runtime startup policy is unavailable")
            })
    }

    pub(super) async fn verify_retained_policy_readback(
        &self,
        handle: &RuntimeHandle,
        transition: &layer2_core::sandbox::RetainedRuntimeTransition,
        boot_id: &str,
    ) -> Result<layer3_adapter::RuntimeStartupPolicyObservation, WorkerFailure> {
        let runtime = RuntimeStatusRequest {
            sandbox_id: transition.request.sandbox_id.to_string(),
            generation: transition.successor_generation,
            home_identity: transition.request.predecessor.home_identity.clone(),
        };
        self.retained_startup_policy()?
            .verify_retained_startup_policy(
                handle,
                &layer3_adapter::RetainedStartupPolicyReadback {
                    runtime: &runtime,
                    boot_id,
                    image: &transition.request.target_image,
                    config_digest: &transition.request.target_config_digest,
                    expectation:
                        layer3_adapter::RetainedStartupPolicyExpectation::HistoricalJournal {
                            enabled: transition.request.journal_recovery,
                        },
                },
            )
            .await
            .map_err(|_| {
                WorkerFailure::retryable(
                    "retained runtime startup policy could not be confirmed on the admitted boot",
                )
            })
    }
}

impl SandboxWorker {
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
        self.resume_retained_sandbox_with(
            store,
            ctx,
            sandbox,
            admitted_image,
            generation,
            funded_until,
        )
        .await
    }

    pub(super) async fn resume_retained_sandbox_with(
        &self,
        store: &impl RetainedTransitionPermitStore,
        ctx: &OperationContext,
        sandbox: &Sandbox,
        admitted_image: &str,
        generation: u64,
        funded_until: Option<u64>,
    ) -> Result<(RuntimeHandle, RuntimeStatus), RetainedEffectError> {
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
        let lease = sandbox
            .in_flight_operation()
            .ok_or(RetainedEffectError::CustodyLost)?;
        sandbox
            .verify_revive_home(home, lease)
            .map_err(|error| AdapterError::Rejected(error.to_string()))?;
        if admitted_image.is_empty() || generation <= home.source_generation {
            return Err(AdapterError::Rejected("Op 7 admission changed".into()).into());
        }

        let previous = retained_runtime_request(sandbox, binding, &self.config.deployment_id)?;
        let mut successor = RuntimeProvisionRequest::new(
            generation,
            retained_revive_successor(sandbox, &previous, generation).spec,
        );
        assert_eq!(
            successor.spec.runtime_image.as_deref(),
            Some(binding.runtime_version.as_str()),
            "Op 7 must launch the recorded image",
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

    pub(super) async fn retained_transition_permit(
        &self,
        store: &impl RetainedTransitionPermitStore,
        ctx: &OperationContext,
        sandbox: &Sandbox,
        adoption: &layer3_adapter::RuntimeAdoptionRequest,
        action: layer3_adapter::RuntimeTransitionAction,
        effect: &str,
    ) -> std::result::Result<layer3_adapter::RuntimeTransitionPermit, RetainedEffectError> {
        let unavailable = |error: layer2_core::sandbox::store::SandboxStoreError| {
            AdapterError::Unavailable(error.to_string())
        };
        match store
            .read_or_reserve(ctx, sandbox, None)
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
            .read_or_reserve(ctx, sandbox, Some(&proposed))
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
}

pub(super) fn retained_revive_successor(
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

pub(super) fn retained_revive_batch(
    authority: ReopenAuthority<'_>,
    sandbox: &Sandbox,
    participants: &[(Agent, Worktree)],
    tombstones: Vec<RetainedDirectoryTombstone>,
    credential: CredentialPlan,
    open_key: &str,
) -> Result<RetainedReopenBatch, PhaseBError> {
    let mut slots = Vec::with_capacity(participants.len());
    for (agent, worktree) in participants {
        let options = runtime_options(agent, sandbox, worktree);
        let conversation = agent
            .conversation
            .conversation_id
            .as_deref()
            .ok_or(PhaseBError::Fatal)?;
        let open = AgentOpenRequest::new(open_key, options, Some(conversation.to_owned()));
        let launch = layer3_adapter::codex::render_launch(&open).map_err(retained_phase_b_error)?;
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
    RetainedReopenBatch::new(authority, credential, tombstones, slots)
        .map_err(retained_phase_b_error)
}

#[cfg(test)]
pub(super) mod fixture {
    use super::*;
    use crate::sandbox::worker::fenced_timeout::{Outcome, PhaseBError};
    use layer2_core::sandbox::store::InMemorySandboxStore;
    use std::time::SystemTime;

    pub(in crate::sandbox::worker::lifecycle) struct FixturePermitStore<'a> {
        pub store: &'a InMemorySandboxStore,
        pub clock: &'a FixtureClock,
    }

    #[async_trait::async_trait]
    impl RetainedTransitionPermitStore for FixturePermitStore<'_> {
        async fn read_or_reserve(
            &self,
            ctx: &OperationContext,
            expected: &Sandbox,
            proposed: Option<&RuntimeTransitionPermit>,
        ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
            match self.store.numbered_retained_transition_permit(
                expected,
                &ctx.lease,
                self.clock.now_ms(),
                proposed,
            ) {
                Ok(permit) => Ok(Confirmed::Replayed(permit)),
                Err(SandboxStoreError::Conflict | SandboxStoreError::NotFound) => {
                    Ok(Confirmed::Superseded)
                }
                Err(error) => Err(error),
            }
        }
    }

    pub(in crate::sandbox::worker::lifecycle) struct FixtureClock {
        admitted_at: SystemTime,
        admitted_ms: i64,
        started: tokio::time::Instant,
    }

    impl FixtureClock {
        pub fn new(admitted_at: SystemTime) -> Result<Self, SandboxStoreError> {
            let admitted_ms = admitted_at
                .duration_since(SystemTime::UNIX_EPOCH)
                .ok()
                .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
                .ok_or(SandboxStoreError::InvalidTransaction(
                    "invalid fixture clock",
                ))?;
            Ok(Self {
                admitted_at,
                admitted_ms,
                started: tokio::time::Instant::now(),
            })
        }

        pub fn now(&self) -> SystemTime {
            self.admitted_at + self.started.elapsed()
        }

        pub fn now_ms(&self) -> i64 {
            self.admitted_ms.saturating_add(
                i64::try_from(self.started.elapsed().as_millis()).unwrap_or(i64::MAX),
            )
        }
    }

    pub(in crate::sandbox::worker::lifecycle) fn defer(
        store: &InMemorySandboxStore,
        claim: &OperationContext,
        now_ms: i64,
        error: PhaseBError,
    ) -> Result<Outcome, SandboxStoreError> {
        let marked = match error {
            PhaseBError::CustodyLost => return Ok(Outcome::StaleFence),
            PhaseBError::RetryAfter(delay) => {
                let ready_at_ms = now_ms
                    .checked_add(i64::try_from(delay.as_millis()).map_err(|_| {
                        SandboxStoreError::InvalidTransaction("invalid fixture retry delay")
                    })?)
                    .ok_or(SandboxStoreError::InvalidTransaction(
                        "invalid fixture retry time",
                    ))?;
                if ready_at_ms < claim.lease.deadline_at_ms {
                    return store
                        .schedule_numbered_sandbox_retry(
                            &claim.sandbox_id,
                            &claim.lease,
                            claim.attempt,
                            now_ms,
                            ready_at_ms,
                        )
                        .map(|applied| {
                            if applied {
                                Outcome::RetryScheduled
                            } else {
                                Outcome::StaleFence
                            }
                        });
                }
                store.mark_numbered_sandbox_rollback(
                    &claim.sandbox_id,
                    &claim.lease,
                    claim.attempt,
                    now_ms,
                )?
            }
            PhaseBError::Fatal => store.mark_numbered_sandbox_rollback(
                &claim.sandbox_id,
                &claim.lease,
                claim.attempt,
                now_ms,
            )?,
        };
        Ok(if marked {
            Outcome::AwaitingQuiescence
        } else {
            Outcome::StaleFence
        })
    }
}
