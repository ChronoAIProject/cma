use super::*;
use cma_sandbox_ops::lifecycle_authority_rules as lifecycle_rules;
use submission::{SubmissionError, SubmissionOutcome};

impl InlineAgentLifecycle {
    pub(super) fn authority(
        &self,
        caller: &Caller,
        context: Option<&CallerContext>,
    ) -> Result<BotOwnerAuthority, AgentLifecycleProvisioningError> {
        let context = context.ok_or(AgentLifecycleProvisioningError::Forbidden)?;
        if context.caller.subject != caller.subject || !context.validate_principal() {
            return Err(AgentLifecycleProvisioningError::Forbidden);
        }
        BotOwnerAuthority::new(
            context.clone(),
            ResourceOwner::Person {
                subject: caller.subject.clone(),
            },
            None,
        )
        .map_err(|_| AgentLifecycleProvisioningError::Forbidden)
    }

    pub(crate) fn with_failure_metadata(self: Arc<Self>, enabled: bool) -> Arc<Self> {
        self.failure_metadata_enabled
            .set(enabled)
            .expect("lifecycle failure writer is configured once before use");
        self
    }

    pub(super) async fn replay_receipt(
        &self,
        caller: &Caller,
        actor: Option<&layer2_core::resource_access::ResourceActor>,
        request: &AgentLifecycleCreateRequest,
        key: &str,
        submission: Option<&layer1_public::rest::creation_outcomes::Submission>,
    ) -> Result<Option<SubmissionOutcome>, SubmissionError> {
        let Some(record) = self
            .operations
            .replay(&caller.subject, key, request)
            .await
            .map_err(ingress_replay_error)?
        else {
            return Ok(None);
        };
        self.authorize_contextual_replay(caller, actor, request, record.sandbox_id.as_deref())
            .await?;
        if layer1_public::rest::creation_outcomes::is_covered_key(key) {
            let submission = submission.ok_or(AgentLifecycleProvisioningError::Unavailable)?;
            match lifecycle_rules::lifecycle_replay_qualification(
                submission.replay_operation_id.as_deref(),
                &record.id,
                record
                    .creation_wire
                    .as_ref()
                    .map(|wire| (wire.deployment.as_str(), wire.digest.as_str())),
                &submission.deployment,
                &submission.wire_digest,
            ) {
                lifecycle_rules::ReplayQualification::StaleFence => {
                    return Err(SubmissionError::StaleFence);
                }
                lifecycle_rules::ReplayQualification::MissingWire => {
                    return Err(AgentLifecycleProvisioningError::Unavailable.into());
                }
                lifecycle_rules::ReplayQualification::Allowed => {}
            }
        }
        let terminal = record.terminal_receipt().map_err(ingress_replay_error)?;
        let shard_id = record.shard_id.unwrap_or_else(|| {
            layer2_core::operation_keys::sandbox_shard_id(
                record.sandbox_id.as_deref().unwrap_or(&record.id),
            )
        });
        Ok(Some(self.project_replay(
            record.id,
            record.status,
            terminal,
            shard_id,
        )))
    }

    pub(super) async fn authorize_contextual_replay(
        &self,
        caller: &Caller,
        actor: Option<&layer2_core::resource_access::ResourceActor>,
        request: &AgentLifecycleCreateRequest,
        recorded_parent: Option<&str>,
    ) -> Result<(), AgentLifecycleProvisioningError> {
        match lifecycle_rules::lifecycle_contextual_replay(
            request.workspace_id.is_some() || request.sandbox_id.is_some(),
            actor.map(|actor| actor.ordinary_subject().map(SubjectId::as_str)),
            caller.subject.as_str(),
        ) {
            lifecycle_rules::ContextualReplay::NoParent => return Ok(()),
            lifecycle_rules::ContextualReplay::Forbidden => {
                return Err(AgentLifecycleProvisioningError::Forbidden);
            }
            lifecycle_rules::ContextualReplay::ObserveParent => {}
        }
        let parent = if let Some(workspace_id) = &request.workspace_id {
            self.workspaces
                .read(caller, &layer2_core::WorkspaceId(workspace_id.clone()))
                .await
                .map_err(workspace_error)?
                .sandbox_id
        } else {
            SandboxId(request.sandbox_id.clone().expect("contextual Sandbox ID"))
        };
        if !lifecycle_rules::lifecycle_retained_parent(recorded_parent, parent.as_str()) {
            return Err(AgentLifecycleProvisioningError::Forbidden);
        }
        self.sandbox
            .read(caller, &parent)
            .await
            .map_err(|error| match error {
                SandboxServiceError::NotFound => AgentLifecycleProvisioningError::Forbidden,
                error => sandbox_error(error),
            })?;
        Ok(())
    }

    pub(super) fn project_replay(
        &self,
        id: String,
        phase: String,
        terminal: Option<(u16, Vec<u8>)>,
        shard_id: u16,
    ) -> SubmissionOutcome {
        if let Some((status, body)) = terminal {
            tracing::debug!(operation = %id, status, "replaying terminal creation receipt");
            return SubmissionOutcome::Terminal { id, status, body };
        }
        self.in_flight(id, phase, shard_id)
    }

    pub(super) fn in_flight(&self, id: String, status: String, shard_id: u16) -> SubmissionOutcome {
        self.creation_wake.notify_one();
        tracing::debug!(operation = %id, %status, shard_id, "creation scheduler notified after durable admission");
        SubmissionOutcome::InFlight(AgentLifecycleCreateReceipt { id, status })
    }

    pub(super) async fn check_capacity(
        &self,
        caller: &Caller,
        request: &AgentLifecycleCreateRequest,
        key: &str,
        submission: Option<&layer1_public::rest::creation_outcomes::Submission>,
    ) -> Result<Option<SubmissionOutcome>, SubmissionError> {
        if request.sandbox_id.is_some() || request.workspace_id.is_some() {
            return Ok(None);
        }
        let capacity = self.sandbox.capacity(caller).await.map_err(sandbox_error)?;
        if capacity.available > 0 {
            return Ok(None);
        }
        // Another caller with this exact intent may have committed during the read.
        if let Some(receipt) = self
            .replay_receipt(caller, None, request, key, submission)
            .await?
        {
            return Ok(Some(receipt));
        }
        Err(AgentLifecycleProvisioningError::SandboxLimitReached {
            limit: capacity.limit,
            live: capacity.live,
            quota_usage: Some(capacity.quota_usage()),
        }
        .into())
    }
}

pub(super) fn ingress_replay_error(error: layer2_core::StoreError) -> SubmissionError {
    match error {
        layer2_core::StoreError::RevisionConflict { .. } => {
            tracing::debug!("creation replay rejected a changed request");
            SubmissionError::PayloadMismatch
        }
        error => validation::operation_error(error).into(),
    }
}

pub(super) fn sandbox_admission_error(
    error: SandboxServiceError,
    profile: &SandboxProfileRef,
) -> AgentLifecycleProvisioningError {
    let services = match error {
        SandboxServiceError::ConnectionsRequired { services } => services
            .into_iter()
            .map(|service| service.to_string())
            .collect(),
        SandboxServiceError::CredentialSetupRequired => vec!["cma-credentials".into()],
        error => return sandbox_error(error),
    };
    AgentLifecycleProvisioningError::ConnectionRequired {
        services,
        connection_target: connection_profile_target(profile),
    }
}

impl InlineAgentLifecycle {
    #[cfg(test)]
    pub(super) async fn admit_operation(
        &self,
        caller: &Caller,
        context: Option<&CallerContext>,
        delegated_credential: Option<&str>,
        request: AgentLifecycleCreateRequest,
        submission: (
            &str,
            Option<layer1_public::rest::creation_outcomes::Submission>,
        ),
        instructions: &str,
    ) -> Result<CreateResult, SubmissionError> {
        self.admit_operation_in_parent(
            caller,
            context,
            delegated_credential,
            request,
            submission,
            (instructions, None),
        )
        .await
    }

    pub(super) async fn admit_operation_in_parent(
        &self,
        caller: &Caller,
        context: Option<&CallerContext>,
        delegated_credential: Option<&str>,
        request: AgentLifecycleCreateRequest,
        (idempotency_key, submission): (
            &str,
            Option<layer1_public::rest::creation_outcomes::Submission>,
        ),
        (instructions, parent): (&str, Option<SandboxId>),
    ) -> Result<CreateResult, SubmissionError> {
        use crate::store::LifecycleCreateError;
        use layer2_core::released_runtime::ReleasedLane;

        // Explicit Image Manager selections hold their own authority.
        let explicit = match &request.image {
            Some(image) => Some(
                self.image_resolver
                    .resolve(delegated_credential, image)
                    .await?,
            ),
            None => None,
        };
        let behavior = if self.managed_repository_preflight.get() == Some(&true)
            && request.repository.is_some()
            && request.sandbox_id.is_none()
            && request.workspace_id.is_none()
        {
            if self.public_repository_writer.get() == Some(&true)
                && request.repository.as_ref().is_some_and(|repository| {
                    repository.operation.is_none() && repository.connection_id.is_none()
                })
            {
                LifecycleBehavior::RepositoryChoice
            } else {
                LifecycleBehavior::ManagedRepository
            }
        } else {
            LifecycleBehavior::PromptRepository
        };
        let lane = crate::store::managed_lifecycle_release_lane(&request, behavior);
        for attempt in 0..4 {
            let selected = if parent.is_none() {
                self.selected_pool(&request).await?
            } else {
                None
            };
            let capacity = selected
                .as_ref()
                .map_or(self.capacity, |pool| pool.capacity);
            let managed_selection = selected.filter(|_| request.image.is_none());
            let captured = lane
                .filter(|_| managed_selection.is_none())
                .and_then(|_| self.released.get())
                .map(|source| source.snapshot());
            let image = match (managed_selection.as_ref(), lane, &captured) {
                (Some(pool), _, _) => Some(pool.image.clone()),
                (None, Some(ReleasedLane::Machine), snapshot) => snapshot
                    .as_ref()
                    .and_then(|release| release.machine.clone())
                    .or_else(|| {
                        snapshot
                            .is_none()
                            .then(|| self.machine_sandbox_image.clone())
                            .flatten()
                    })
                    .ok_or_else(|| {
                        AgentLifecycleProvisioningError::Invalid(
                            "Machine Included is not available in this deployment".into(),
                        )
                    })
                    .map(Some)?,
                (None, Some(ReleasedLane::Agent), Some(release)) => Some(release.agent.clone()),
                _ => explicit.clone(),
            };
            let resolved_image = self
                .resolve_desktop_image(caller, context, &request, image, capacity)
                .await?;
            let input = LifecycleInput {
                behavior,
                managed_agent_instructions: Some(instructions.into()),
                setup_message: Some(if behavior == LifecycleBehavior::RepositoryChoice {
                    validation::public_repository_setup_message(&request)
                } else {
                    validation::setup_message(&request)
                }),
                request: request.clone(),
                resolved_image,
                capacity: Some(capacity),
                sandbox_availability: layer2_core::profiles::SandboxProfileAvailability {
                    always_keep_alive: true,
                    ..Default::default()
                },
                capabilities: caller.authorization.iter().collect(),
                actor: context.map(|context| context.actor.clone()),
            };
            let mut admission = crate::store::LifecycleAdmission::from((input, parent.clone()));
            admission.selection = managed_selection;
            match self
                .operations
                .create_with_submission(
                    &caller.subject,
                    idempotency_key,
                    admission,
                    submission.clone(),
                    captured.as_ref().zip(lane),
                )
                .await
            {
                Err(LifecycleCreateError::StaleReleasedRuntime) if attempt < 3 => {
                    if let Some(source) = self.released.get() {
                        source.refresh_after_stale().await;
                    }
                    tokio::task::yield_now().await;
                }
                result => {
                    return result.map_err(|error| match error {
                        LifecycleCreateError::Store(error) => ingress_replay_error(error),
                        error => validation::creation_error(error).into(),
                    })
                }
            }
        }
        Err(AgentLifecycleProvisioningError::Unavailable.into())
    }
}

pub(super) fn connection_profile_target(profile: &SandboxProfileRef) -> serde_json::Value {
    json!({"type":"sandbox_profile", "profile":profile})
}

pub(super) async fn create_sandbox_with_fence(
    service: &layer2_core::sandbox::SandboxService,
    caller: &layer2_core::Caller,
    profile: layer2_core::profiles::SandboxProfileRef,
    agent_name: &str,
    lease: &LifecycleLease,
    creation_fence: Option<layer2_core::sandbox::store::CreationFence>,
    connection: Option<layer2_core::sandbox::InitialServiceConnection>,
) -> Result<layer2_core::sandbox::Sandbox, SandboxServiceError> {
    let mut request = layer2_core::sandbox::CreateSandbox {
        profile,
        name: Some(sandbox_name(agent_name, &lease.id)),
        confirmed_digest: None,
        origin: layer2_core::sandbox::SandboxOrigin::Lifecycle {
            operation_id: lease.id.clone(),
        },
    };
    match service
        .create_for_lifecycle_with_connection(
            caller,
            request.clone(),
            &lease.token,
            creation_fence.clone(),
            connection.clone(),
        )
        .await
    {
        // A pre-update worker may have committed the old name, then lost the
        // response before persisting its child ID. Replay still verifies the
        // exact owner, operation, profile and historical name in the service.
        Err(SandboxServiceError::SandboxOriginConflict) => {
            request.name = Some(legacy_sandbox_name(agent_name));
            service
                .create_for_lifecycle_with_connection(
                    caller,
                    request,
                    &lease.token,
                    creation_fence,
                    connection,
                )
                .await
        }
        result => result,
    }
}

fn legacy_sandbox_name(agent_name: &str) -> String {
    let mut end = agent_name.len().min(56);
    while !agent_name.is_char_boundary(end) {
        end -= 1;
    }
    format!("{} sandbox", &agent_name[..end])
}

fn sandbox_name(agent_name: &str, operation_id: &str) -> String {
    // The durable operation's full UUID keeps repeated titles distinct and a
    // lost admission response replayable. Reserve its bytes before truncating
    // the display prefix to the Sandbox's 64-byte name limit.
    let suffix = format!(" sandbox {operation_id}");
    let mut end = agent_name.len().min(64_usize.saturating_sub(suffix.len()));
    while !agent_name.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{suffix}", &agent_name[..end])
}

#[cfg(test)]
#[path = "agent_lifecycle_sandbox_name_tests.rs"]
mod sandbox_name_tests;
