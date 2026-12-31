use crate::rules::{
    failure_disposition, frozen_launch_inputs, retry_delay_seconds, worker_caller_authority,
    worker_catalogue_profile_recheck, worker_effect_result_id, worker_existing_conversation_slots,
    worker_fence, worker_frozen_context_key_matches, worker_frozen_profile_source,
    worker_frozen_revision_observation, worker_poll_delay_floor, worker_service_repair_observation,
    FailureDisposition, FrozenContextKeyView, FrozenProfileObservation, FrozenProfileSource,
    FrozenRevisionObservation, WorkerEffectKind, WorkerLaunchAuthority, WorkerServiceRepair,
    WorkerServiceStatus,
};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use layer2_core::profiles::content_digest;
use layer2_core::trigger_domain::{
    Launch, LaunchCommit, LaunchEventKind, ResolvedResource, ResolvedTriggerProfiles,
    ServiceRequirement, ServiceRequirementState, TriggerRevision, TriggerTarget,
    MAX_LAUNCH_RETRY_DELAY_SECONDS,
};
use layer2_core::{rfc3339_at, AgentId, Authorization, Caller, Capability, SandboxId, WorkspaceId};

use super::driver::LaunchResourceError;
use super::{LaunchWorker, LaunchWorkerError};

macro_rules! launch_state_observation {
    ($state:expr) => {
        match $state {
            layer2_core::trigger_domain::LaunchState::Draft => {
                crate::rules::WorkerLaunchState::Draft
            }
            layer2_core::trigger_domain::LaunchState::Resolving => {
                crate::rules::WorkerLaunchState::Resolving
            }
            layer2_core::trigger_domain::LaunchState::SandboxPending => {
                crate::rules::WorkerLaunchState::SandboxPending
            }
            layer2_core::trigger_domain::LaunchState::WorkspacePending => {
                crate::rules::WorkerLaunchState::WorkspacePending
            }
            layer2_core::trigger_domain::LaunchState::AgentPending => {
                crate::rules::WorkerLaunchState::AgentPending
            }
            layer2_core::trigger_domain::LaunchState::MessagePending => {
                crate::rules::WorkerLaunchState::MessagePending
            }
            layer2_core::trigger_domain::LaunchState::Ready => {
                crate::rules::WorkerLaunchState::Ready
            }
            layer2_core::trigger_domain::LaunchState::Completed => {
                crate::rules::WorkerLaunchState::Completed
            }
            layer2_core::trigger_domain::LaunchState::FailedRetryable => {
                crate::rules::WorkerLaunchState::FailedRetryable
            }
            layer2_core::trigger_domain::LaunchState::FailedTerminal => {
                crate::rules::WorkerLaunchState::FailedTerminal
            }
            layer2_core::trigger_domain::LaunchState::Cancelled => {
                crate::rules::WorkerLaunchState::Cancelled
            }
        }
    };
}
pub(super) use launch_state_observation;

// formal: no decision — Borrow the original ID and project each resolution variant to its corresponding rule input.
pub(super) fn resource_assignment<T>(
    resolution: &ResolvedResource<T>,
) -> crate::rules::WorkerResourceAssignment<&T> {
    use crate::rules::WorkerResourceAssignment;
    match resolution {
        ResolvedResource::Pending => WorkerResourceAssignment::Pending,
        ResolvedResource::Reused(id) => WorkerResourceAssignment::Reused(id),
        ResolvedResource::Created(id) => WorkerResourceAssignment::Created(id),
    }
}

// formal: core — Select the three original reused IDs only on a completed first message. | rules::worker_existing_conversation_slots
pub(super) fn existing_conversation_slots(
    launch: &Launch,
) -> Option<(&SandboxId, &WorkspaceId, &AgentId)> {
    worker_existing_conversation_slots(
        resource_assignment(&launch.resolution.sandbox),
        resource_assignment(&launch.resolution.workspace),
        resource_assignment(&launch.resolution.agent),
        launch.first_message,
    )
}

// formal: core — Observe the exact returned IDs and service states before authorizing a refresh. | rules::worker_service_repair_observation
pub(super) fn service_requirement_observation(
    requested: &str,
    requirements: &[ServiceRequirement],
) -> WorkerServiceRepair<ServiceRequirementState> {
    let observed = requirements
        .iter()
        .map(|requirement| {
            let status = match requirement.state {
                ServiceRequirementState::Satisfied => WorkerServiceStatus::Satisfied,
                unmet => WorkerServiceStatus::Unmet(unmet),
            };
            (requirement.service.as_str(), status)
        })
        .collect::<Vec<_>>();
    worker_service_repair_observation(requested, &observed)
}

pub(super) struct FrozenLaunchContext {
    pub(super) revision: TriggerRevision,
    pub(super) profiles: ResolvedTriggerProfiles,
}

#[derive(Default)]
pub(super) struct FrozenContextCache {
    value: Option<(FrozenContextKey, Arc<FrozenLaunchContext>)>,
}

struct FrozenContextKey {
    launch_id: layer2_core::LaunchId,
    revision_digest: String,
    existing: Option<(SandboxId, WorkspaceId, AgentId)>,
}

impl FrozenContextKey {
    // formal: core — Capture the original Launch ID, revision and checked existing conversation slots. | rules::worker_existing_conversation_slots
    fn for_launch(launch: &Launch) -> Self {
        Self {
            launch_id: launch.id.clone(),
            revision_digest: launch.revision_digest.clone(),
            existing: existing_conversation_slots(launch).map(|(sandbox, workspace, agent)| {
                (sandbox.clone(), workspace.clone(), agent.clone())
            }),
        }
    }

    // formal: no decision — Borrow all original fields of the stored cache key.
    fn view(&self) -> FrozenContextKeyView<'_> {
        FrozenContextKeyView {
            launch: self.launch_id.as_str(),
            frozen_revision: &self.revision_digest,
            existing: self.existing.as_ref().map(|(sandbox, workspace, agent)| {
                (sandbox.as_str(), workspace.as_str(), agent.as_str())
            }),
        }
    }
}

impl FrozenLaunchContext {
    fn validate(&self, launch: &Launch, target: &TriggerTarget) -> Result<(), LaunchWorkerError> {
        self.revision
            .validate()
            .map_err(|error| corrupt(error.to_string()))?;
        let profiles = &self.profiles;
        let mut expected = vec![
            (
                target.sandbox_profile.id.as_str(),
                target.sandbox_profile.revision,
            ),
            (
                target.workspace_profile.id.as_str(),
                target.workspace_profile.revision,
            ),
            (
                target.agent_profile.id.as_str(),
                target.agent_profile.revision,
            ),
        ];
        expected.extend(
            profiles
                .sandbox
                .content
                .workspace_profiles
                .iter()
                .map(|reference| (reference.id.as_str(), reference.revision)),
        );
        let sandbox_digest = content_digest(&profiles.sandbox.content).ok();
        let workspace_digest = content_digest(&profiles.workspace.content).ok();
        let agent_digest = content_digest(&profiles.agent.content).ok();
        let nested_digests: Vec<_> = profiles
            .sandbox_workspaces
            .iter()
            .map(|revision| content_digest(&revision.content).ok())
            .collect();
        let mut observed = vec![
            FrozenProfileObservation {
                id: profiles.sandbox.profile_id.as_str(),
                revision: profiles.sandbox.revision,
                digest: &profiles.sandbox.digest,
                computed_digest: sandbox_digest.as_deref(),
            },
            FrozenProfileObservation {
                id: profiles.workspace.profile_id.as_str(),
                revision: profiles.workspace.revision,
                digest: &profiles.workspace.digest,
                computed_digest: workspace_digest.as_deref(),
            },
            FrozenProfileObservation {
                id: profiles.agent.profile_id.as_str(),
                revision: profiles.agent.revision,
                digest: &profiles.agent.digest,
                computed_digest: agent_digest.as_deref(),
            },
        ];
        observed.extend(profiles.sandbox_workspaces.iter().zip(&nested_digests).map(
            |(revision, digest)| FrozenProfileObservation {
                id: revision.profile_id.as_str(),
                revision: revision.revision,
                digest: &revision.digest,
                computed_digest: digest.as_deref(),
            },
        ));
        frozen_launch_inputs(
            &self.revision.digest,
            &launch.revision_digest,
            &expected,
            &observed,
            corrupt("frozen Trigger inputs do not match the Launch".into()),
        )
    }
}

impl LaunchWorker {
    // formal: core — Reuse an exact frozen context or validate a fresh one before returning it. | rules::worker_frozen_context_key_matches
    pub(super) async fn cached_frozen_context(
        &self,
        launch: Launch,
        now: SystemTime,
        cache: &mut FrozenContextCache,
    ) -> Result<Option<(Launch, Arc<FrozenLaunchContext>)>, LaunchWorkerError> {
        let key = FrozenContextKey::for_launch(&launch);
        if let Some((cached_key, context)) = &cache.value {
            if worker_frozen_context_key_matches(cached_key.view(), key.view()) {
                // Exact inputs remain cached within this scheduled run. New
                // catalogue effects serialize at admission; a terminal refusal
                // rechecks publisher erasure before it is settled.
                return Ok(Some((launch, Arc::clone(context))));
            }
        }
        // Cache only immutable, validated inputs for this scheduled run. Control,
        // cancellation and resource readiness are checked anew at every durable claim.
        // Switching to an existing conversation invalidates the cache to retain its pins.
        cache.value = None;
        let Some((launch, context)) = self.load_frozen_context(launch, now).await? else {
            return Ok(None);
        };
        let context = Arc::new(context);
        cache.value = Some((key, Arc::clone(&context)));
        Ok(Some((launch, context)))
    }

    pub(super) async fn load_frozen_context(
        &self,
        launch: Launch,
        now: SystemTime,
    ) -> Result<Option<(Launch, FrozenLaunchContext)>, LaunchWorkerError> {
        let observed = self
            .resources
            .trigger_revision(&launch.trigger_id, &launch.revision_digest)
            .await;
        let revision = match worker_frozen_revision_observation(observed) {
            FrozenRevisionObservation::Found(revision) => revision,
            FrozenRevisionObservation::CheckErasure => {
                let failure = self.missing_trigger_revision(&launch).await?;
                self.settle_resource_failure(launch, failure, now).await?;
                return Ok(None);
            }
            FrozenRevisionObservation::Refuse(failure) => {
                self.settle_resource_failure(launch, failure, now).await?;
                return Ok(None);
            }
        };
        let retained = match worker_frozen_profile_source(revision.publisher_deleted) {
            FrozenProfileSource::RetainedAdmission => {
                self.retained_agent_target(&launch).await.map(Some)
            }
            FrozenProfileSource::ExistingOrCatalogue => {
                self.existing_conversation_target(
                    &launch,
                    revision.content.target.machine_included(),
                )
                .await
            }
        };
        let catalogue_target = matches!(&retained, Ok(None));
        let target = match retained {
            Ok(Some(target)) => target,
            Ok(None) => revision.content.target.clone(),
            Err(failure) => {
                self.settle_resource_failure(launch, failure, now).await?;
                return Ok(None);
            }
        };
        let profiles = match self.resources.frozen_profiles(&target).await {
            Ok(profiles) => profiles,
            Err(mut failure) => {
                if worker_catalogue_profile_recheck(
                    catalogue_target,
                    revision.publisher_deleted,
                    failure.code,
                ) {
                    // Erasure can sanitize the publisher and delete an unreferenced
                    // Profile after this claim read the ordinary Trigger revision.
                    failure = self.recheck_publisher_erasure(&launch, failure).await?;
                }
                self.settle_resource_failure(launch, failure, now).await?;
                return Ok(None);
            }
        };
        let context = FrozenLaunchContext { revision, profiles };
        if let Err(error) = context.validate(&launch, &target) {
            self.settle_resource_failure(
                launch,
                LaunchResourceError::terminal(
                    "frozen_launch_invalid",
                    "Frozen launch inputs are not usable",
                ),
                now,
            )
            .await?;
            tracing::error!(error = %error, "frozen launch validation failed");
            return Ok(None);
        }
        Ok(Some((launch, context)))
    }

    pub(super) async fn commit(
        &self,
        expected_revision: u64,
        launch: Launch,
        event_at: String,
        events: Vec<LaunchEventKind>,
    ) -> Result<Launch, LaunchWorkerError> {
        self.launches
            .commit_launch(LaunchCommit {
                expected_revision,
                launch,
                event_at,
                events,
            })
            .await
            .map_err(Into::into)
    }

    // formal: core — Use the checked minimum for Ready monitoring and keep the original configured duration otherwise. | rules::worker_poll_delay_floor
    pub(super) async fn defer(
        &self,
        mut launch: Launch,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let expected = launch.revision;
        let fence = self.fence(&launch)?;
        let at = rfc3339_at(now);
        let delay = worker_poll_delay_floor(
            launch_state_observation!(launch.state),
            self.config.poll_delay.as_secs(),
        )
        .map(Duration::from_secs)
        .unwrap_or(self.config.poll_delay);
        let events = launch
            .defer_worker_launch(
                &self.config.holder,
                fence,
                rfc3339_at(now + delay),
                at.clone(),
            )
            .map_err(domain_error)?;
        self.commit(expected, launch, at, events).await?;
        Ok(())
    }

    // formal: core — Apply the checked choice to defer, retry or record the exact provider refusal. | rules::failure_disposition
    pub(super) async fn settle_resource_failure(
        &self,
        mut launch: Launch,
        failure: LaunchResourceError,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let disposition = failure_disposition(
            launch_state_observation!(launch.state),
            failure.retryable,
            launch
                .work
                .effect
                .as_ref()
                .map(|effect| super::effects::worker_effect_state(effect.state)),
        );
        if disposition == FailureDisposition::DeferReady {
            tracing::error!(
                launch_id = %launch.id,
                code = failure.code,
                "ready Launch dependency could not be observed"
            );
            return self.defer(launch, now).await;
        }
        if disposition == FailureDisposition::DeferApplied {
            return self.defer(launch, now).await;
        }
        let expected = launch.revision;
        let fence = self.fence(&launch)?;
        let at = rfc3339_at(now);
        let events = if disposition == FailureDisposition::Retry {
            launch.retry_worker_launch(
                &self.config.holder,
                fence,
                failure.code.into(),
                failure.safe_detail.into(),
                self.retry_at(&launch, now),
                at.clone(),
            )
        } else {
            launch.fail_worker_launch(
                &self.config.holder,
                fence,
                failure.code.into(),
                failure.safe_detail.into(),
                at.clone(),
            )
        }
        .map_err(domain_error)?;
        self.commit(expected, launch, at, events).await?;
        Ok(())
    }

    // formal: core — Construct the resource caller from the original owner and its single checked capability. | rules::worker_caller_authority
    pub(super) fn caller(&self, launch: &Launch) -> (Caller, Capability) {
        let authority = match launch.authority {
            layer2_core::trigger_domain::LaunchAuthorityClass::Visitor => {
                WorkerLaunchAuthority::Visitor
            }
            layer2_core::trigger_domain::LaunchAuthorityClass::SandboxCreator => {
                WorkerLaunchAuthority::SandboxCreator
            }
        };
        let (owner, capability) = worker_caller_authority(launch.owner.clone(), authority);
        (
            Caller::new(owner, Authorization::new(std::iter::once(capability))),
            capability,
        )
    }

    // formal: core — Project the configured holder and persisted lease holder and fence to the exact authority boundary. | rules::worker_fence
    pub(super) fn fence(&self, launch: &Launch) -> Result<u64, LaunchWorkerError> {
        worker_fence(
            &self.config.holder,
            launch
                .work
                .lease
                .as_ref()
                .map(|lease| (lease.holder.as_str(), lease.fence)),
        )
        .ok_or_else(|| corrupt("claimed Launch has no matching worker fence".into()))
    }

    // formal: core — Supply the captured base delay, persisted attempt count and durable cap, then format the computed deadline. | rules::retry_delay_seconds
    fn retry_at(&self, launch: &Launch, now: SystemTime) -> String {
        let seconds = retry_delay_seconds(
            self.config.retry_delay.as_secs(),
            launch.work.attempts,
            MAX_LAUNCH_RETRY_DELAY_SECONDS,
        );
        rfc3339_at(now + Duration::from_secs(seconds))
    }
}

// formal: core — Check the original Sandbox result ID before wrapping it as a Sandbox ID. | rules::worker_effect_result_id
pub(super) fn validate_sandbox_id(value: &str) -> Result<SandboxId, LaunchResourceError> {
    worker_effect_result_id(WorkerEffectKind::CreateSandbox, value)
        .then(|| SandboxId(value.into()))
        .ok_or_else(invalid_effect_result)
}

// formal: core — Check the original Workspace result ID before wrapping it as a Workspace ID. | rules::worker_effect_result_id
pub(super) fn validate_workspace_id(value: &str) -> Result<WorkspaceId, LaunchResourceError> {
    worker_effect_result_id(WorkerEffectKind::CreateWorkspace, value)
        .then(|| WorkspaceId(value.into()))
        .ok_or_else(invalid_effect_result)
}

// formal: core — Check the original Agent result ID before wrapping it as an Agent ID. | rules::worker_effect_result_id
pub(super) fn validate_agent_id(value: &str) -> Result<AgentId, LaunchResourceError> {
    worker_effect_result_id(WorkerEffectKind::CreateAgent, value)
        .then(|| AgentId(value.into()))
        .ok_or_else(invalid_effect_result)
}

// formal: no decision — Render the supplied domain code and field in the typed worker corruption refusal.
pub(super) fn domain_error(error: layer2_core::trigger_domain::TriggerError) -> LaunchWorkerError {
    corrupt(format!("{} at {}", error.code, error.field))
}

// formal: no decision — Carry supplied detail in the typed worker corruption refusal.
pub(super) fn corrupt(detail: String) -> LaunchWorkerError {
    LaunchWorkerError::Corrupt(detail)
}

pub(super) fn missing_resource(resource: &'static str) -> LaunchResourceError {
    LaunchResourceError::terminal(
        "launch_resource_missing",
        match resource {
            "sandbox" => "The Sandbox selected for this launch is unavailable",
            "workspace" => "The Workspace selected for this launch is unavailable",
            "agent" => "The Agent selected for this launch is unavailable",
            _ => "A resource selected for this launch is unavailable",
        },
    )
}

// formal: no decision — Construct the fixed invalid-resource-evidence refusal.
fn invalid_effect_result() -> LaunchResourceError {
    LaunchResourceError::terminal(
        "launch_effect_result_invalid",
        "A launch dependency returned invalid resource evidence",
    )
}
