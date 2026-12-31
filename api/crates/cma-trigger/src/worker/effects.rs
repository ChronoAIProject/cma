use crate::rules::{
    worker_checkpoint_matches, worker_effect_binding_revision,
    worker_effect_checkpoint_read_needed, worker_effect_dispatchable, worker_effect_kind_matches,
    worker_effect_readback_needed, worker_effect_recheck_checkpoint, worker_effect_result_id,
    worker_recorded_effect, AgentBindingRevision, RecordedEffect, WorkerEffectKind,
    WorkerEffectState,
};
use std::time::SystemTime;

use layer2_core::rfc3339_at;
use layer2_core::trigger_domain::{Launch, LaunchEffectKind, LaunchEffectState};

use super::driver::{LaunchResourceEffect, LaunchResourceError};
use super::support::domain_error;
use super::{LaunchWorker, LaunchWorkerError};

pub(super) enum EffectOutcome {
    Applied {
        launch: Box<Launch>,
        result_id: String,
    },
    Halted,
}

impl LaunchWorker {
    // formal: no decision — Box the effect future and forward the original Launch, request and time.
    pub(super) fn apply_effect(
        &self,
        launch: Launch,
        request: LaunchResourceEffect,
        now: SystemTime,
    ) -> impl std::future::Future<Output = Result<EffectOutcome, LaunchWorkerError>> + '_ {
        Box::pin(self.apply_effect_inner(launch, request, now))
    }

    async fn apply_effect_inner(
        &self,
        mut launch: Launch,
        request: LaunchResourceEffect,
        now: SystemTime,
    ) -> Result<EffectOutcome, LaunchWorkerError> {
        let kind = request.kind();
        let requested = worker_effect_kind(kind);
        let recorded = launch
            .work
            .effect
            .as_ref()
            .map(|effect| worker_effect_kind(effect.kind));
        if !worker_effect_kind_matches(recorded, requested) {
            self.settle_resource_failure(launch, invalid_effect(), now)
                .await?;
            return Ok(EffectOutcome::Halted);
        }
        match self.checkpoint_blocks_effect(&launch, kind).await {
            Ok(Some(sandbox)) => {
                self.defer_for_checkpoint(launch, &sandbox, now).await?;
                return Ok(EffectOutcome::Halted);
            }
            Ok(None) => {}
            Err(failure) => {
                self.settle_resource_failure(launch, failure, now).await?;
                return Ok(EffectOutcome::Halted);
            }
        }
        if launch.work.effect.is_none() {
            launch = self.prepare_effect(launch, kind, now).await?;
        }
        let persisted = launch.work.effect.as_ref().map(|effect| {
            (
                worker_effect_state(effect.state),
                effect.result_id.as_deref(),
            )
        });
        match worker_recorded_effect(persisted) {
            RecordedEffect::Replay(result_id) => {
                let result_id = result_id.map(str::to_owned).ok_or_else(|| {
                    LaunchWorkerError::Corrupt("applied effect has no result".into())
                })?;
                return Ok(EffectOutcome::Applied {
                    launch: Box::new(launch),
                    result_id,
                });
            }
            RecordedEffect::Begin => launch = self.mark_effect_executing(launch, now).await?,
            RecordedEffect::Continue => {}
        }
        let state = launch
            .work
            .effect
            .as_ref()
            .map(|effect| effect.state)
            .ok_or_else(|| LaunchWorkerError::Corrupt("launch effect disappeared".into()))?;
        let ready = worker_effect_state(state);
        if !worker_effect_dispatchable(ready) {
            self.settle_resource_failure(launch, invalid_effect(), now)
                .await?;
            return Ok(EffectOutcome::Halted);
        }

        let result_id = match self.resources.apply(request).await {
            Ok(result_id) if valid_effect_result(kind, &result_id) => result_id,
            Ok(_) => {
                self.settle_resource_failure(launch, invalid_effect_result(), now)
                    .await?;
                return Ok(EffectOutcome::Halted);
            }
            Err(failure) => {
                if worker_effect_recheck_checkpoint(failure.code) {
                    if let Ok(Some(sandbox)) = self.checkpoint_blocks_effect(&launch, kind).await {
                        self.defer_for_checkpoint(launch, &sandbox, now).await?;
                        return Ok(EffectOutcome::Halted);
                    }
                }
                let failure = self.recheck_publisher_refusal(&launch, failure).await?;
                self.settle_resource_failure(launch, failure, now).await?;
                return Ok(EffectOutcome::Halted);
            }
        };
        if worker_effect_readback_needed(requested, launch.input_protocol.is_some()) {
            let durable = self
                .launches
                .launch(&launch.id, &launch.owner)
                .await?
                .ok_or_else(|| LaunchWorkerError::Corrupt("accepted Launch disappeared".into()))?;
            let mut expected = launch.clone();
            match worker_effect_binding_revision(
                expected.revision,
                expected.input_binding_sha256.as_deref(),
                durable.input_binding_sha256.as_deref(),
            ) {
                AgentBindingRevision::Unchanged => {}
                AgentBindingRevision::Added(revision) => {
                    expected.input_binding_sha256 = durable.input_binding_sha256.clone();
                    expected.first_message_command = durable.first_message_command.clone();
                    expected.revision = revision;
                }
                AgentBindingRevision::Exhausted => {
                    return Err(LaunchWorkerError::Corrupt(
                        "Launch revision overflow".into(),
                    ));
                }
            }
            if durable != expected {
                return Err(layer2_core::trigger_domain::LaunchStoreError::Conflict {
                    expected: launch.revision,
                    actual: durable.revision,
                }
                .into());
            }
            launch = durable;
        }
        let expected = launch.revision;
        let fence = self.fence(&launch)?;
        let at = rfc3339_at(now);
        let events = match state {
            LaunchEffectState::Executing => {
                launch
                    .mark_worker_effect_applied(
                        &self.config.holder,
                        fence,
                        result_id.clone(),
                        at.clone(),
                    )
                    .map_err(domain_error)?;
                Vec::new()
            }
            LaunchEffectState::RecoveryRequired => launch
                .reconcile_worker_effect(
                    &self.config.holder,
                    fence,
                    kind,
                    result_id.clone(),
                    at.clone(),
                )
                .map_err(domain_error)?,
            LaunchEffectState::Prepared | LaunchEffectState::Applied => unreachable!("checked"),
        };
        let launch = self.commit(expected, launch, at, events).await?;
        Ok(EffectOutcome::Applied {
            launch: Box::new(launch),
            result_id,
        })
    }

    // formal: core — Read the checkpoint only for eligible effects and compare the original Sandbox and owner. | rules::worker_effect_checkpoint_read_needed
    async fn checkpoint_blocks_effect(
        &self,
        launch: &Launch,
        kind: LaunchEffectKind,
    ) -> Result<Option<layer2_core::sandbox::Sandbox>, LaunchResourceError> {
        if !worker_effect_checkpoint_read_needed(
            worker_effect_kind(kind),
            launch
                .work
                .effect
                .as_ref()
                .map(|effect| worker_effect_state(effect.state)),
        ) {
            return Ok(None);
        }
        let Some(id) = launch.resolution.sandbox.id() else {
            return Err(invalid_effect());
        };
        let sandbox = self.resources.sandbox(id).await?;
        Ok(sandbox.filter(|sandbox| {
            worker_checkpoint_matches(
                id.as_str(),
                launch.owner.as_str(),
                sandbox.id.as_str(),
                sandbox.owner.as_str(),
                sandbox.status == layer2_core::sandbox::SandboxStatus::Active,
                sandbox.lifecycle.checkpoint_capture.is_some(),
            )
        }))
    }

    // formal: core — Check the exact lease holder before deferring with the recorded Sandbox and configured poll delay. | rules::worker_fence
    async fn defer_for_checkpoint(
        &self,
        mut launch: Launch,
        sandbox: &layer2_core::sandbox::Sandbox,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let expected = launch.revision;
        let fence = self.fence(&launch)?;
        let at = rfc3339_at(now);
        let events = launch
            .defer_worker_for_checkpoint(
                sandbox,
                &self.config.holder,
                fence,
                rfc3339_at(now + self.config.poll_delay),
                at.clone(),
            )
            .map_err(domain_error)?;
        self.commit(expected, launch, at, events).await?;
        Ok(())
    }

    // formal: core — Check the exact lease holder before recording and committing the requested effect. | rules::worker_fence
    async fn prepare_effect(
        &self,
        mut launch: Launch,
        kind: LaunchEffectKind,
        now: SystemTime,
    ) -> Result<Launch, LaunchWorkerError> {
        let expected = launch.revision;
        let fence = self.fence(&launch)?;
        let at = rfc3339_at(now);
        let events = launch
            .prepare_worker_effect(&self.config.holder, fence, kind, at.clone())
            .map_err(domain_error)?;
        self.commit(expected, launch, at, events).await
    }

    // formal: core — Check the exact lease holder before marking the original Launch effect executing. | rules::worker_fence
    async fn mark_effect_executing(
        &self,
        mut launch: Launch,
        now: SystemTime,
    ) -> Result<Launch, LaunchWorkerError> {
        let expected = launch.revision;
        let fence = self.fence(&launch)?;
        let at = rfc3339_at(now);
        launch
            .mark_worker_effect_executing(&self.config.holder, fence, at.clone())
            .map_err(domain_error)?;
        self.commit(expected, launch, at, Vec::new()).await
    }
}

// formal: no decision — Project each durable effect tag to the matching checked worker tag.
pub(super) fn worker_effect_kind(kind: LaunchEffectKind) -> WorkerEffectKind {
    match kind {
        LaunchEffectKind::CreateSandbox => WorkerEffectKind::CreateSandbox,
        LaunchEffectKind::ReviveSandbox => WorkerEffectKind::ReviveSandbox,
        LaunchEffectKind::RepairSandboxServiceGrant => WorkerEffectKind::RepairSandboxServiceGrant,
        LaunchEffectKind::CreateWorkspace => WorkerEffectKind::CreateWorkspace,
        LaunchEffectKind::CreateAgent => WorkerEffectKind::CreateAgent,
    }
}

// formal: no decision — Project each durable effect state to its matching checked state.
pub(super) fn worker_effect_state(state: LaunchEffectState) -> WorkerEffectState {
    match state {
        LaunchEffectState::Prepared => WorkerEffectState::Prepared,
        LaunchEffectState::Executing => WorkerEffectState::Executing,
        LaunchEffectState::RecoveryRequired => WorkerEffectState::RecoveryRequired,
        LaunchEffectState::Applied => WorkerEffectState::Applied,
    }
}

// formal: core — Project the effect tag and check the original result ID. | rules::worker_effect_result_id
fn valid_effect_result(kind: LaunchEffectKind, value: &str) -> bool {
    worker_effect_result_id(worker_effect_kind(kind), value)
}

// formal: no decision — Construct the fixed invalid durable effect refusal.
fn invalid_effect() -> LaunchResourceError {
    LaunchResourceError::terminal(
        "launch_effect_invalid",
        "Durable launch effect data is not usable",
    )
}

// formal: no decision — Construct the fixed invalid effect-result refusal.
fn invalid_effect_result() -> LaunchResourceError {
    LaunchResourceError::terminal(
        "launch_effect_result_invalid",
        "A launch dependency returned invalid resource evidence",
    )
}
