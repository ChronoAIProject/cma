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
    AdapterError, RuntimeAdoptionRequest, RuntimeHandle, RuntimeProvisionRequest, RuntimeStatus,
    RuntimeTransitionPermit,
};
use layer3_adapter::{AgentOpenRequest, ConversationId};

use super::super::SandboxWorker;
use super::support::RetainedEffectError;
use crate::sandbox::runtime_attachment::retained_runtime_request;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::MongoSandboxStore;

#[async_trait::async_trait]
pub(super) trait RetainedTransitionPermitStore: Sync {
    fn require_placement(&self, ctx: &OperationContext) -> Result<(), RetainedEffectError>;
    async fn dispatched_boot(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<(String, String)>, SandboxStoreError>;
    async fn scoped_replay(
        &self,
        ctx: &OperationContext,
        sandbox: &Sandbox,
        action: layer3_adapter::RuntimeTransitionAction,
    ) -> Result<Option<RuntimeTransitionPermit>, RetainedEffectError>;
    async fn stopped_source(
        &self,
        ctx: &OperationContext,
        adapter: &dyn layer3_adapter::SandboxAdapter,
        adoption: &RuntimeAdoptionRequest,
    ) -> Result<Option<layer3_adapter::RetainedStartupPolicyPredecessor>, RetainedEffectError>;

    async fn read_or_reserve(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError>;
}

#[async_trait::async_trait]
impl RetainedTransitionPermitStore for MongoSandboxStore {
    fn require_placement(&self, ctx: &OperationContext) -> Result<(), RetainedEffectError> {
        require_provider_placement(ctx)
    }
    async fn dispatched_boot(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<(String, String)>, SandboxStoreError> {
        Ok(self
            .read_revive_receiver_dispatch(ctx)
            .await?
            .map(|dispatch| (dispatch.runtime_id, dispatch.boot_id)))
    }
    async fn scoped_replay(
        &self,
        ctx: &OperationContext,
        _: &Sandbox,
        action: layer3_adapter::RuntimeTransitionAction,
    ) -> Result<Option<RuntimeTransitionPermit>, RetainedEffectError> {
        use crate::sandbox::worker::{pause_suspend_replay_permit, revive_resume_replay_permit};
        match action {
            layer3_adapter::RuntimeTransitionAction::Resume => revive_resume_replay_permit(ctx),
            layer3_adapter::RuntimeTransitionAction::Suspend => pause_suspend_replay_permit(ctx),
        }
        .map_err(super::support::retained_scope_error)
    }
    async fn stopped_source(
        &self,
        ctx: &OperationContext,
        _: &dyn layer3_adapter::SandboxAdapter,
        _: &RuntimeAdoptionRequest,
    ) -> Result<Option<layer3_adapter::RetainedStartupPolicyPredecessor>, RetainedEffectError> {
        crate::sandbox::worker::stopped_sandbox_provider(ctx)
            .map_err(super::support::retained_scope_error)
    }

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

/// The durable dispatch and the outbound payload must name the same receiver.
pub(super) fn revive_receiver_identity(
    batch: &super::reopen_owned::RetainedReopenBatch,
    observed: &RuntimeStatus,
) -> Result<layer3_adapter::wire::v4::RuntimeIdentity, RetainedEffectError> {
    let identity = layer3_adapter::wire::v4::RuntimeIdentity {
        sandbox_id: observed.sandbox_id.clone(),
        generation: observed.generation,
        home_identity: observed.home_identity.clone(),
        boot_id: observed.boot_id.clone(),
    };
    if batch
        .request()
        .provenance
        .as_ref()
        .is_none_or(|provenance| provenance.runtime != identity)
    {
        return Err(AdapterError::Rejected(
            "Revive payload receiver differs from verified boot".into(),
        )
        .into());
    }
    Ok(identity)
}

impl SandboxWorker {
    /// Reconfirm the exact replacement boot immediately before sending the
    /// already durably admitted batch.
    pub(super) async fn send_confirmed_revive_batch(
        &self,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        runtime: &RuntimeHandle,
        receiver: &layer3_adapter::wire::v4::RuntimeIdentity,
        batch: super::reopen_owned::RetainedReopenBatch,
        dispatch: &super::conversations::RetainedReopenDispatch,
    ) -> Result<super::conversations::DispatchedRetainedReopen, RetainedEffectError> {
        use layer2_core::sandbox::store::SandboxStoreError;

        crate::sandbox::worker::with_confirmed_sandbox_receiver(
            ctx,
            runtime,
            receiver,
            batch.send(self.dependencies.adapter.as_ref(), runtime, dispatch),
        )
        .await
        .map_err(|error| match error {
            SandboxStoreError::Conflict | SandboxStoreError::NotFound => {
                RetainedEffectError::CustodyLost
            }
            SandboxStoreError::Unavailable(message) => AdapterError::Unavailable(message).into(),
            other => AdapterError::Rejected(other.to_string()).into(),
        })?
        .ok_or(RetainedEffectError::CustodyLost)?
        .map_err(RetainedEffectError::from)
    }

    /// Qualify the stopped native predecessor before any Op 7 launch exists.
    /// Receiver-bound effects require their own fresh boot authority.
    pub(in crate::sandbox) async fn prove_stopped_without_revive_launch(
        &self,
        store: &crate::store::MongoSandboxStore,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
    ) -> Result<
        Option<layer3_adapter::RetainedStartupPolicyPredecessor>,
        crate::sandbox::worker::fenced_timeout::PhaseBError,
    > {
        use crate::sandbox::worker::fenced_timeout::PhaseBError;
        use layer2_core::sandbox::store::SandboxStoreError;

        let store_error = |error| match error {
            SandboxStoreError::Conflict | SandboxStoreError::NotFound => PhaseBError::CustodyLost,
            SandboxStoreError::Unavailable(_) => {
                PhaseBError::RetryAfter(std::time::Duration::from_secs(1))
            }
            _ => PhaseBError::Fatal,
        };
        let Some(admission) = store
            .read_revive_unlaunched_source(ctx)
            .await
            .map_err(store_error)?
        else {
            return Ok(None);
        };
        let binding = admission
            .retained_runtime_binding()
            .ok_or(PhaseBError::CustodyLost)?;
        let source = retained_runtime_request(&admission, binding, &self.config.deployment_id)
            .map_err(super::support::retained_phase_b_error)?;
        let Some(policy) = self.dependencies.adapter.retained_startup_policy() else {
            return Ok(None);
        };
        let Some(home) = source.spec.home_volume.as_ref() else {
            return Ok(None);
        };
        let Some(native) = home.receipt.native_authority.as_ref() else {
            return Ok(None);
        };
        let Ok(observed) = policy.inspect_retained_startup_policy(&source).await else {
            return Ok(None);
        };
        if observed.uid != native.sandbox_uid
            || home.identity().ok().as_ref() != Some(&observed.home_identity)
            || observed.generation != source.generation
            || source.expected_image.as_ref() != Some(&observed.image)
            || observed.resource_version.is_empty()
            || store
                .read_revive_unlaunched_source(ctx)
                .await
                .map_err(store_error)?
                .as_ref()
                != Some(&admission)
        {
            return Ok(None);
        }
        Ok(Some(observed))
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
        let dispatched = store
            .dispatched_boot(ctx)
            .await
            .map_err(super::support::retained_store_error)?;
        let handle = if let Some(dispatch) = &dispatched {
            // The replacement boot already exists. Reconfirm it below
            // without issuing a second provider mutation.
            RuntimeHandle(dispatch.0.clone())
        } else {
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
            store.require_placement(ctx)?;
            adapter
                .resume_runtime_with_permit(&previous, &successor, &permit)
                .await?
        };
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
            || dispatched
                .as_ref()
                .is_some_and(|dispatch| dispatch.1 != status.boot_id)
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
        use layer3_adapter::RuntimeTransitionAction;

        store.require_placement(ctx)?;
        let scoped_replay = store.scoped_replay(ctx, sandbox, action).await?;
        let stopped = if action == RuntimeTransitionAction::Resume && scoped_replay.is_none() {
            Some(
                store
                    .stopped_source(ctx, self.dependencies.adapter.as_ref(), adoption)
                    .await?
                    .ok_or(RetainedEffectError::CustodyLost)?,
            )
        } else {
            None
        };

        match store
            .read_or_reserve(ctx, sandbox, None)
            .await
            .map_err(super::support::retained_store_error)?
        {
            Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit)) => {
                if scoped_replay.as_ref() != Some(&permit) {
                    return Err(RetainedEffectError::CustodyLost);
                }
                return Ok(permit);
            }
            Confirmed::Applied(None) | Confirmed::Replayed(None) if scoped_replay.is_none() => {}
            _ => return Err(RetainedEffectError::CustodyLost),
        }
        let key = ctx.keys().supervisor_operation_key(effect);
        let proposed = self
            .dependencies
            .adapter
            .prepare_runtime_transition(adoption, key.as_str(), action)
            .await?;
        if let Some(stopped) = &stopped {
            if proposed.controller_uid != stopped.uid
                || proposed.resource_version != stopped.resource_version
            {
                return Err(AdapterError::Rejected(
                    "Op 7 retained provider revision changed before Resume admission".into(),
                )
                .into());
            }
        }
        store.require_placement(ctx)?;
        match store
            .read_or_reserve(ctx, sandbox, Some(&proposed))
            .await
            .map_err(super::support::retained_store_error)?
        {
            Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit))
                if permit == proposed =>
            {
                Ok(permit)
            }
            Confirmed::StaleFence
            | Confirmed::Superseded
            | Confirmed::Applied(Some(_))
            | Confirmed::Replayed(Some(_)) => Err(RetainedEffectError::CustodyLost),
            Confirmed::Applied(None) | Confirmed::Replayed(None) => Err(AdapterError::Rejected(
                "retained transition permit is absent after reservation".into(),
            )
            .into()),
        }
    }
}

pub(super) fn require_provider_placement(
    ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
) -> Result<(), RetainedEffectError> {
    crate::sandbox::worker::require_sandbox_provider_placement(ctx)
        .map_err(super::support::retained_scope_error)
}

/// Rollback confirmation reports a withdrawn claim as an absent proof.
pub(super) fn rollback_provider_placement(
    ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
) -> layer3_adapter::Result<bool> {
    rollback_scope_result(
        crate::sandbox::worker::require_sandbox_provider_placement(ctx).map(|()| true),
    )
}

pub(super) fn provider_replay_authorized(
    ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
    permit: &layer3_adapter::RuntimeTransitionPermit,
) -> layer3_adapter::Result<bool> {
    use crate::sandbox::worker::{pause_suspend_replay_permit, revive_resume_replay_permit};
    let scoped = match permit.action {
        layer3_adapter::RuntimeTransitionAction::Suspend => pause_suspend_replay_permit(ctx),
        layer3_adapter::RuntimeTransitionAction::Resume => revive_resume_replay_permit(ctx),
    };
    if !rollback_scope_result(scoped.map(|scoped| scoped.as_ref() == Some(permit)))? {
        return Ok(false);
    }
    rollback_provider_placement(ctx)
}

fn rollback_scope_result(
    result: Result<bool, crate::sandbox::worker::fenced_timeout::PhaseBError>,
) -> layer3_adapter::Result<bool> {
    use crate::sandbox::worker::fenced_timeout::PhaseBError;
    match result {
        Ok(valid) => Ok(valid),
        Err(PhaseBError::CustodyLost) => Ok(false),
        Err(PhaseBError::RetryAfter(_)) => Err(AdapterError::Unavailable(
            "retained provider scope temporarily unavailable".into(),
        )),
        Err(PhaseBError::Fatal) => Err(AdapterError::Rejected(
            "retained provider scope refused".into(),
        )),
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
pub(super) mod fixture;
