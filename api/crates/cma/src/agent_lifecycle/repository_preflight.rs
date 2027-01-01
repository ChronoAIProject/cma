//! Verify a fresh, owner-scoped repository snapshot before paid allocation.

use crate::store::{PublicRepositoryPin, RepositoryAccessPin};
use crate::trigger::{GitHubRepositoryCheck, GitHubScopeCheck, GITHUB_SERVICE};
use layer1_public::rest::{
    AgentLifecycleRepository, GitHubRepositoryNeed, RepositoryAccessRefusal, RepositoryScopeRepair,
};
use layer2_core::profiles::authoring::{
    AuthoringSourceError, RepositoryRequest, RepositoryResolution,
};
use layer2_core::sandbox::{
    InitialServiceConnection, RepositoryCredentialRequirement, ServiceConnectionSelection,
};

use cma_sandbox_ops::credential_material_rules::RepositoryRequirement;
use cma_sandbox_ops::lifecycle_managed_repository::publish_managed_repository;
use cma_sandbox_ops::lifecycle_managed_repository_rules::{
    lifecycle_legacy_repository, lifecycle_legacy_repository_response, lifecycle_managed_image,
    lifecycle_managed_repository_enabled, lifecycle_managed_repository_matches,
    lifecycle_managed_repository_response, lifecycle_repository_connection_action,
    lifecycle_repository_preflight, lifecycle_repository_profile_adds_github,
    LifecycleAuthoringRefusal, LifecycleAuthoringResolution, LifecycleLegacyRepository,
    LifecycleManagedImage, LifecycleManagedRepositoryPin, LifecycleManagedRepositoryRequest,
    LifecycleRepositoryConnection, LifecycleRepositoryConnectionAction,
    LifecycleRepositoryConnectionObservation, LifecycleRepositoryMode,
    LifecycleRepositoryObservation, LifecycleRepositoryPinAction, LifecycleRepositoryPreflight,
    LifecycleRepositoryProof, LifecycleRepositoryRepair, LifecycleRepositoryResponse,
    LifecycleRepositoryRoute, LifecycleRepositorySetup,
};
use cma_sandbox_ops::lifecycle_public_repository::{
    public_repository_allocation, public_repository_initial, public_repository_retry,
    LifecyclePublicRequest, LifecyclePublicRetry,
};
use cma_sandbox_ops::lifecycle_public_repository_rules::{
    lifecycle_public_image_allocation, lifecycle_public_pin_application,
    LifecyclePublicOwnedSandbox, LifecyclePublicPin,
};

use super::*;

#[async_trait]
pub(super) trait RepositoryReadiness: Send + Sync {
    /// Resolve the exact repository with the owner and service credential mode
    /// that the runtime will use. A public metadata lookup cannot supply this proof.
    async fn resolve_for_runtime(
        &self,
        owner: &SubjectId,
        repository: &AgentLifecycleRepository,
    ) -> Result<String, AuthoringSourceError>;
}

impl InlineAgentLifecycle {
    pub(super) fn with_managed_repository_preflight(self: Arc<Self>, enabled: bool) -> Arc<Self> {
        self.managed_repository_preflight
            .set(enabled)
            .expect("repository preflight is configured once before use");
        self
    }

    pub(crate) fn with_repository_preflight_config(
        self: Arc<Self>,
        config: &crate::config::Config,
        broker: Arc<crate::trigger::CmaServiceConnectionBroker>,
    ) -> Arc<Self> {
        let lifecycle =
            self.with_managed_repository_preflight(config.features.github_repository_preflight);
        assert!(lifecycle.managed_repository_broker.set(broker).is_ok());
        lifecycle
            .managed_repository_runtime_images
            .set((
                config.runtime.sandbox_image.clone(),
                config.runtime.github_repository_runtime_images.clone(),
            ))
            .expect("repository runtime qualification is configured once before use");
        lifecycle
    }

    #[cfg(test)]
    pub(in crate::agent_lifecycle) fn with_repository_preflight(
        self: Arc<Self>,
        probe: Arc<dyn RepositoryReadiness>,
    ) -> Arc<Self> {
        assert!(self.repository_preflight.set(probe).is_ok());
        self
    }

    // formal: blocked — Preserve source authority and route the original request before the provider and Store calls. | lifecycle Store, provider and managed feature lock | cma_sandbox_ops::lifecycle_managed_repository_rules::lifecycle_repository_preflight | lifecycle_validation::repository_preflight_retains_public_and_managed_route_precedence
    pub(super) async fn preflight_repository(
        &self,
        caller: &Caller,
        input: &mut ProvisionInput,
        retained_commit: Option<&str>,
        retained_public: Option<&PublicRepositoryPin>,
    ) -> Result<(), AgentLifecycleProvisioningError> {
        let repository = input.request.repository.as_ref();
        let mode = match input.behavior {
            LifecycleBehavior::Legacy => LifecycleRepositoryMode::Legacy,
            LifecycleBehavior::PromptRepository => LifecycleRepositoryMode::PromptRepository,
            LifecycleBehavior::ManagedRepository => LifecycleRepositoryMode::ManagedRepository,
            LifecycleBehavior::RepositoryChoice => LifecycleRepositoryMode::RepositoryChoice,
            LifecycleBehavior::PublicRepository => LifecycleRepositoryMode::PublicRepository,
        };
        let route = lifecycle_repository_preflight(LifecycleRepositoryPreflight {
            mode,
            request_sandbox: input.request.sandbox_id.is_some(),
            request_workspace: input.request.workspace_id.is_some(),
            repository: repository.is_some(),
            requested_operation: repository.and_then(|value| value.operation).is_some(),
            requested_connection: repository
                .and_then(|value| value.connection_id.as_ref())
                .is_some(),
            retained_public_pin: retained_public.is_some(),
            retained_managed_pin: input.repository_access_pin.is_some(),
            retained_commit: retained_commit.is_some(),
        });
        match route {
            LifecycleRepositoryRoute::Skip => return Ok(()),
            LifecycleRepositoryRoute::PublicAuthorityConflict => {
                return Err(AgentLifecycleProvisioningError::Conflict(
                    "Public source preparation cannot carry selected connection authority.".into(),
                ));
            }
            LifecycleRepositoryRoute::PublicModeConflict => {
                return Err(AgentLifecycleProvisioningError::Conflict(
                    "The retained public source does not match the operation mode.".into(),
                ));
            }
            LifecycleRepositoryRoute::RetryPublic => {
                let pin = retained_public.expect("retained pin selected");
                return self.preflight_public_repository(caller, input, pin).await;
            }
            LifecycleRepositoryRoute::PublicOrWait => {
                if self.try_public_repository(input).await? {
                    return Ok(());
                }
                return self.wait_for_public_repository_access(caller, input).await;
            }
            LifecycleRepositoryRoute::WaitForPublic => {
                return self.wait_for_public_repository_access(caller, input).await;
            }
            LifecycleRepositoryRoute::PublicOrManaged => {
                if self.try_public_repository(input).await? {
                    return Ok(());
                }
                input.behavior = LifecycleBehavior::ManagedRepository;
            }
            LifecycleRepositoryRoute::SwitchToManaged => {
                input.behavior = LifecycleBehavior::ManagedRepository;
            }
            LifecycleRepositoryRoute::Managed => {}
            LifecycleRepositoryRoute::LegacyCommit => {
                return self
                    .preflight_legacy_repository(caller, input, retained_commit)
                    .await;
            }
        }
        if !lifecycle_managed_repository_enabled(
            input.repository_access_pin.is_some(),
            self.managed_repository_preflight.get().copied(),
        ) {
            return self.wait_for_public_repository_access(caller, input).await;
        }
        self.preflight_managed_repository(caller, input, retained_commit)
            .await
    }

    // formal: blocked — Resolve and pin the legacy task's original commit with the existing provider and Store. | managed repository checks, Store and provider deadline | cma_sandbox_ops::lifecycle_managed_repository_rules::lifecycle_legacy_repository | lifecycle_validation::legacy_repository_retains_commit_without_a_probe
    async fn preflight_legacy_repository(
        &self,
        caller: &Caller,
        input: &mut ProvisionInput,
        retained_commit: Option<&str>,
    ) -> Result<(), AgentLifecycleProvisioningError> {
        let probe = self.repository_preflight.get();
        let commit = match lifecycle_legacy_repository(
            input.request.initial_message.is_some(),
            retained_commit,
            input.existing_sandbox_id.is_some(),
            probe.is_some(),
        ) {
            LifecycleLegacyRepository::Skip => return Ok(()),
            LifecycleLegacyRepository::ExistingCommit(commit) => valid_commit(commit)?,
            LifecycleLegacyRepository::Resolve => {
                let probe = probe.expect("selected repository readiness provider");
                self.require_repository_connections(caller, input).await?;
                let repository = input
                    .request
                    .repository
                    .as_ref()
                    .expect("repository checked by caller");
                let commit = resolve(probe.as_ref(), &caller.subject, repository).await?;
                self.operations
                    .pin_repository_commit(&input.lease, &commit)
                    .await
                    .map_err(|_| AgentLifecycleProvisioningError::Unavailable)?;
                tracing::debug!(
                    "Repository admission pinned the verified commit before allocation"
                );
                commit
            }
        };
        if let Some(repository) = &mut input.request.repository {
            repository.reference = Some(commit);
        }
        Ok(())
    }

    // formal: blocked — Forward each authority, image and broker refusal immediately before writing a new pin. | Sandbox Store and provider | cma_sandbox_ops::lifecycle_managed_repository_rules::lifecycle_managed_repository_matches | lifecycle_validation::managed_repository_publication_orders_pin_before_apply
    async fn preflight_managed_repository(
        &self,
        caller: &Caller,
        input: &mut ProvisionInput,
        retained_commit: Option<&str>,
    ) -> Result<(), AgentLifecycleProvisioningError> {
        use RepositoryAccessRefusal as Refusal;
        let repository = input
            .request
            .repository
            .as_ref()
            .expect("repository checked by caller");
        let need = repository
            .operation
            .unwrap_or(GitHubRepositoryNeed::PrivateRepositoryRead);
        let requirement = match need {
            GitHubRepositoryNeed::PublicRepositoryWrite => {
                RepositoryCredentialRequirement::PublicRepositoryWrite
            }
            GitHubRepositoryNeed::PrivateRepositoryRead => {
                RepositoryCredentialRequirement::PrivateRepositoryRead
            }
        };
        let pin = input.repository_access_pin.as_ref();
        let selected = pin.map(|pin| pin.connection.selection.connection_id.as_str());
        let authority = LifecycleManagedRepositoryRequest {
            owner: caller.subject.as_str(),
            repository: &repository.url,
            requirement: repository_requirement_view(requirement),
            connection: repository.connection_id.as_deref(),
            commit: retained_commit,
        };
        let retained = pin.map(|pin| LifecycleManagedRepositoryPin {
            owner: &pin.owner,
            repository: &pin.repository,
            requirement: repository_requirement_view(pin.connection.requirement),
            service: pin.connection.selection.service.as_str(),
            connection: pin.connection.selection.connection_id.as_str(),
            commit: &pin.commit,
        });
        if !lifecycle_managed_repository_matches(authority, retained) {
            return Err(AgentLifecycleProvisioningError::Conflict(
                "The retained GitHub repository authorization does not match this request.".into(),
            ));
        }

        let configuration = self.managed_repository_runtime_images.get();
        let roster = configuration
            .map(|(_, qualified)| qualified.iter().map(String::as_str).collect::<Vec<_>>());
        let configured = configuration
            .zip(roster.as_deref())
            .map(|((default, _), qualified)| (default.as_str(), qualified));
        let image = match lifecycle_managed_image(
            configured,
            pin.map(|pin| pin.runtime_image.as_str()),
            input.runtime_image.as_deref(),
        ) {
            LifecycleManagedImage::Qualified(image) => image,
            LifecycleManagedImage::Unconfigured => {
                return self
                    .wait_for_managed_repository_access(
                        caller,
                        input,
                        Refusal::VerificationUnavailable,
                        None,
                    )
                    .await;
            }
            LifecycleManagedImage::Unsupported => {
                return self
                    .wait_for_managed_repository_access(
                        caller,
                        input,
                        Refusal::RuntimeUnsupported,
                        None,
                    )
                    .await;
            }
        };

        let Some(broker) = self.managed_repository_broker.get() else {
            return self
                .wait_for_managed_repository_access(
                    caller,
                    input,
                    Refusal::VerificationUnavailable,
                    None,
                )
                .await;
        };
        let check = broker
            .verify_github_repository(
                &caller.subject,
                repository,
                requirement,
                selected,
                retained_commit,
            )
            .await;
        let observation = match &check {
            GitHubRepositoryCheck::Verified(proof) => {
                LifecycleRepositoryObservation::Verified(LifecycleRepositoryProof {
                    commit: &proof.commit,
                    connection: &proof.connection_id,
                    repository: &proof.repository,
                })
            }
            GitHubRepositoryCheck::RepositoryUnavailable => {
                LifecycleRepositoryObservation::RepositoryUnavailable
            }
            GitHubRepositoryCheck::ReferenceUnavailable => {
                LifecycleRepositoryObservation::ReferenceUnavailable
            }
            GitHubRepositoryCheck::Scope(scope) => match scope {
                GitHubScopeCheck::MissingConnection => {
                    LifecycleRepositoryObservation::MissingConnection
                }
                GitHubScopeCheck::InsufficientScope {
                    connection_id,
                    required_scope,
                    manage_url,
                } => LifecycleRepositoryObservation::InsufficientScope(LifecycleRepositoryRepair {
                    connection: connection_id,
                    required_scope,
                    manage_url,
                }),
                GitHubScopeCheck::ScopeSatisfied { .. } => {
                    LifecycleRepositoryObservation::ScopeSatisfied
                }
                GitHubScopeCheck::VerificationUnavailable => {
                    LifecycleRepositoryObservation::VerificationUnavailable
                }
            },
        };
        let (reason, repair) = match lifecycle_managed_repository_response(observation) {
            LifecycleRepositoryResponse::Publish(proved) => {
                let image = image.to_owned();
                let retained = pin.map(|pin| LifecycleRepositoryConnection {
                    connection: pin.connection.selection.connection_id.as_str(),
                    repository: pin.connection.repository.as_str(),
                });
                let published = publish_managed_repository(
                    proved,
                    retained,
                    input.request.initial_message.is_some(),
                    input.request.desktop,
                    |commit, binding| {
                        let commit = String::from_utf8(commit)
                            .map_err(|_| AgentLifecycleProvisioningError::Unavailable);
                        let owner = caller.subject.to_string();
                        let url = repository.url.clone();
                        let runtime_image = image.clone();
                        let lease = &input.lease;
                        async move {
                            let pin = RepositoryAccessPin {
                                owner,
                                repository: url,
                                commit: commit?,
                                runtime_image,
                                connection: InitialServiceConnection {
                                    selection: ServiceConnectionSelection {
                                        service: layer2_core::ServiceId::new(GITHUB_SERVICE),
                                        connection_id: binding.connection.to_owned(),
                                    },
                                    requirement,
                                    repository: binding.repository.to_owned(),
                                },
                            };
                            self.operations
                                .pin_repository_access(lease, &pin)
                                .await
                                .map_err(|_| AgentLifecycleProvisioningError::Unavailable)?;
                            Ok::<_, AgentLifecycleProvisioningError>(pin)
                        }
                    },
                )
                .await?
                .ok_or(AgentLifecycleProvisioningError::Unavailable)?;
                let (publication, recorded) = published;
                let commit = String::from_utf8(publication.commit)
                    .map_err(|_| AgentLifecycleProvisioningError::Unavailable)?;
                let setup_kind = publication.setup;
                let binding = match publication.binding {
                    LifecycleRepositoryPinAction::Keep(binding)
                    | LifecycleRepositoryPinAction::Record(binding) => binding,
                };
                let repository_url = format!("https://github.com/{}", binding.repository);
                let connection_id = binding.connection.to_owned();
                if let Some(pin) = recorded {
                    input.repository_access_pin = Some(pin);
                }
                input.runtime_image = Some(image);
                let repository = input
                    .request
                    .repository
                    .as_mut()
                    .expect("verified repository exists");
                repository.reference = Some(commit);
                repository.operation = Some(need);
                repository.url = repository_url;
                repository.connection_id = Some(connection_id);
                match setup_kind {
                    LifecycleRepositorySetup::OriginalTask => {}
                    LifecycleRepositorySetup::RepositoryReady
                    | LifecycleRepositorySetup::RepositoryAndDesktopReady => {
                        let mut setup = format!(
                            "CMA prepared the selected GitHub source at commit {}. Confirm the current workspace and report readiness. Preserve all files and local changes. Use gh api with the path in CMA_GITHUB_ACCESS_PATH to read the selected connection's repository access and repair details.",
                            repository.reference.as_deref().expect("commit assigned")
                        );
                        if setup_kind == LifecycleRepositorySetup::RepositoryAndDesktopReady {
                            setup
                                .push_str(" The owner can use the shared desktop for later tasks.");
                        }
                        input.first_message = Some(setup);
                    }
                }
                return Ok(());
            }
            LifecycleRepositoryResponse::RepositoryUnavailable => {
                (Refusal::RepositoryUnavailable, None)
            }
            LifecycleRepositoryResponse::ReferenceUnavailable => {
                (Refusal::ReferenceUnavailable, None)
            }
            LifecycleRepositoryResponse::MissingConnection => (Refusal::MissingConnection, None),
            LifecycleRepositoryResponse::Repair(repair) => (
                Refusal::InsufficientScope,
                Some(RepositoryScopeRepair {
                    connection_id: repair.connection.to_owned(),
                    operation: need,
                    required_scope: repair.required_scope.into(),
                    manage_url: repair.manage_url.to_owned(),
                }),
            ),
            LifecycleRepositoryResponse::VerificationUnavailable => {
                (Refusal::VerificationUnavailable, None)
            }
        };
        self.wait_for_managed_repository_access(caller, input, reason, repair)
            .await
    }

    // formal: blocked — Use the exact original scope roster and the owner profile Store. | Sandbox Store and provider | cma_sandbox_ops::lifecycle_managed_repository_rules::lifecycle_repository_profile_adds_github | lifecycle_validation::repository_repair_keeps_existing_github_scope
    async fn wait_for_managed_repository_access(
        &self,
        caller: &Caller,
        input: &ProvisionInput,
        reason: RepositoryAccessRefusal,
        repair: Option<RepositoryScopeRepair>,
    ) -> Result<(), AgentLifecycleProvisioningError> {
        let mut content = profiles::inline_sandbox_content(
            &input.request,
            input.runtime_image.clone(),
            input.capacity,
            input.limits,
            input.behavior,
            None,
        )?;
        let github = layer2_core::ServiceId::new(GITHUB_SERVICE);
        let scopes: Vec<_> = content
            .service_scopes
            .iter()
            .map(|scope| scope.as_str())
            .collect();
        if lifecycle_repository_profile_adds_github(&scopes) {
            content.service_scopes.push(github);
        }
        let profile = self
            .repository_connection_profile(caller, input, content)
            .await?;
        Err(AgentLifecycleProvisioningError::RepositoryAccessRequired {
            connection_target: admission::connection_profile_target(&profile),
            reason,
            repair: repair.map(Box::new),
        })
    }

    // formal: blocked — Preserve the original Sandbox connection refusal through the owner profile Store. | Sandbox Store and provider | cma_sandbox_ops::lifecycle_managed_repository_rules::lifecycle_repository_connection_action | lifecycle_validation::repository_connection_repair_requires_original_error
    async fn require_repository_connections(
        &self,
        caller: &Caller,
        input: &ProvisionInput,
    ) -> Result<(), AgentLifecycleProvisioningError> {
        let content = profiles::inline_sandbox_content(
            &input.request,
            input.runtime_image.clone(),
            input.capacity,
            input.limits,
            input.behavior,
            None,
        )?;
        let observed = self
            .sandbox
            .check_lifecycle_creation_connections(caller, &content)
            .await;
        use LifecycleRepositoryConnectionObservation as Seen;
        let view = match &observed {
            Ok(()) => Seen::Successful,
            Err(SandboxServiceError::ConnectionsRequired { .. }) => Seen::MissingConnections,
            Err(SandboxServiceError::CredentialSetupRequired) => Seen::MissingCredentialSetup,
            Err(_) => Seen::OtherFailure,
        };
        let error = match lifecycle_repository_connection_action(view) {
            LifecycleRepositoryConnectionAction::Continue => return Ok(()),
            LifecycleRepositoryConnectionAction::OfferRepair => {
                observed.expect_err("repair requires a refusal")
            }
            LifecycleRepositoryConnectionAction::Refuse => {
                return Err(sandbox_error(observed.expect_err("connection refused")))
            }
        };
        // The wizard needs an owner-authorized profile with these exact services.
        // Leave the real Workspace and Sandbox profile keys free for the pinned ref.
        let profile = self
            .repository_connection_profile(caller, input, content)
            .await?;
        Err(admission::sandbox_admission_error(error, &profile))
    }

    async fn repository_connection_profile(
        &self,
        caller: &Caller,
        input: &ProvisionInput,
        content: SandboxProfileContent,
    ) -> Result<SandboxProfileRef, AgentLifecycleProvisioningError> {
        let profiles = self.lifecycle_profiles(&caller.subject, &input.lease);
        let target = profiles
            .create_sandbox_configured_for_owner(
                &caller.subject,
                &format!("agent-manager:{}:repository-connection", input.lease.id),
                layer2_core::profiles::PrivateSandboxProfileInput {
                    name: profiles::display_name(&input.request.name, " connection"),
                    description: "Inline Agent Manager repository connection".into(),
                    content,
                    availability: input.sandbox_availability,
                },
            )
            .await
            .map_err(validation::profile_error)?;
        Ok(SandboxProfileRef {
            id: SandboxProfileId(target.profile_id.to_string()),
            revision: target.revision,
        })
    }
}

// formal: blocked — Read the original provider with the established deadline and project its result through the exact refusal rule. | RepositoryReadiness async trait and Tokio time | cma_sandbox_ops::lifecycle_managed_repository_rules::lifecycle_legacy_repository_response | lifecycle_validation::legacy_repository_provider_dispositions_are_exact
async fn resolve(
    probe: &dyn RepositoryReadiness,
    owner: &SubjectId,
    repository: &AgentLifecycleRepository,
) -> Result<String, AgentLifecycleProvisioningError> {
    let result = tokio::time::timeout(
        Duration::from_secs(8),
        probe.resolve_for_runtime(owner, repository),
    )
    .await;
    use LifecycleAuthoringResolution as Seen;
    let observed = match &result {
        Err(_) => Seen::TimedOut,
        Ok(Ok(commit)) => Seen::Resolved(commit.as_bytes()),
        Ok(Err(error)) => match error {
            AuthoringSourceError::Unavailable(_) => Seen::Unavailable,
            AuthoringSourceError::InvalidResponse(_) => Seen::InvalidResponse,
            AuthoringSourceError::InvalidQuery(_) => Seen::InvalidQuery,
            AuthoringSourceError::SkillsAuthorizationRequired => Seen::SkillsAuthorizationRequired,
            AuthoringSourceError::RepositoryNotFound => Seen::RepositoryNotFound,
            AuthoringSourceError::ReferenceNotFound => Seen::ReferenceNotFound,
        },
    };
    match lifecycle_legacy_repository_response(observed) {
        Ok(commit) => {
            String::from_utf8(commit).map_err(|_| AgentLifecycleProvisioningError::Unavailable)
        }
        Err(LifecycleAuthoringRefusal::RepositoryUnavailable) => {
            Err(AgentLifecycleProvisioningError::Conflict(
                "repository_unavailable: The repository could not be read by this connection."
                    .into(),
            ))
        }
        Err(LifecycleAuthoringRefusal::ReferenceUnavailable) => {
            Err(AgentLifecycleProvisioningError::Conflict(
                "repository_ref_not_found: The requested repository ref could not be read.".into(),
            ))
        }
        Err(LifecycleAuthoringRefusal::VerificationUnavailable) => {
            Err(AgentLifecycleProvisioningError::Unavailable)
        }
    }
}

// formal: blocked — Convert the proved normalized commit bytes to Rust UTF-8 text. | String::from_utf8 | cma_sandbox_ops::lifecycle_managed_repository_rules::lifecycle_normalized_commit | lifecycle_validation::managed_repository_normalizes_only_valid_object_ids
fn valid_commit(commit: &str) -> Result<String, AgentLifecycleProvisioningError> {
    let bytes = cma_sandbox_ops::lifecycle_managed_repository_rules::lifecycle_normalized_commit(
        commit.as_bytes(),
    )
    .ok_or(AgentLifecycleProvisioningError::Unavailable)?;
    String::from_utf8(bytes).map_err(|_| AgentLifecycleProvisioningError::Unavailable)
}

#[cfg(test)]
#[async_trait]
pub(in crate::agent_lifecycle) trait PublicRepositoryReadiness:
    Send + Sync
{
    async fn resolve(
        &self,
        request: &RepositoryRequest,
    ) -> Result<RepositoryResolution, AuthoringSourceError>;
}

impl InlineAgentLifecycle {
    pub(crate) fn with_public_repository_images(
        self: Arc<Self>,
        images: std::collections::BTreeSet<String>,
        writer_enabled: bool,
    ) -> Arc<Self> {
        self.public_repository_writer
            .set(writer_enabled)
            .expect("public repository writer is configured once before use");
        self.public_repository_images
            .set(images)
            .expect("public repository qualification is configured once before use");
        self
    }

    #[cfg(test)]
    pub(in crate::agent_lifecycle) fn with_public_repository_probe(
        self: Arc<Self>,
        probe: Arc<dyn PublicRepositoryReadiness>,
    ) -> Arc<Self> {
        assert!(self.public_repository_probe.set(probe).is_ok());
        self
    }

    // formal: blocked — Bind the real provider and the lease's pin write before applying the prepared snapshot. | public GitHub provider and lifecycle Store | cma_sandbox_ops::lifecycle_public_repository::public_repository_initial | lifecycle_validation::public_initial_persists_only_the_confirmed_snapshot
    async fn try_public_repository(
        &self,
        input: &mut ProvisionInput,
    ) -> Result<bool, AgentLifecycleProvisioningError> {
        let prepared = public_repository_initial(
            LifecyclePublicRequest {
                task: input.first_message.as_deref(),
                sandbox: input.existing_sandbox_id.as_deref(),
            },
            self.public_repository_allocation_enabled(input),
            input.request.repository.as_ref(),
            AgentLifecycleProvisioningError::Unavailable,
            |repository: &AgentLifecycleRepository| {
                let request = RepositoryRequest {
                    url: repository.url.clone(),
                    reference: repository.reference.clone(),
                };
                async move { self.resolve_public_repository(&request).await }
            },
            |resolved: RepositoryResolution| {
                layer3_adapter::public_repository_archive_url(&resolved.url, &resolved.commit_sha)?;
                Some(PublicRepositoryPin {
                    url: resolved.url,
                    commit: resolved.commit_sha,
                })
            },
            async |pin: &PublicRepositoryPin| {
                self.operations
                    .pin_public_repository(&input.lease, pin)
                    .await
                    .map_err(|_| AgentLifecycleProvisioningError::Unavailable)
            },
        )
        .await?;
        let Some(pin) = prepared else {
            return Ok(false);
        };
        Self::apply_public_repository_pin(input, &pin)?;
        Ok(true)
    }

    // formal: blocked — Use the original owner and lease for allocation recovery, marking and the access wait. | public GitHub provider and lifecycle Store | cma_sandbox_ops::lifecycle_public_repository::public_repository_retry | lifecycle_validation::public_retry_waits_or_marks_before_applying_the_original_pin
    async fn preflight_public_repository(
        &self,
        caller: &Caller,
        input: &mut ProvisionInput,
        pin: &PublicRepositoryPin,
    ) -> Result<(), AgentLifecycleProvisioningError> {
        let retry = public_repository_retry(
            LifecyclePublicRequest {
                task: input.first_message.as_deref(),
                sandbox: input.existing_sandbox_id.as_deref(),
            },
            LifecyclePublicPin {
                url: &pin.url,
                commit: &pin.commit,
            },
            async || {
                self.public_repository_allocation(caller, &input.lease.id)
                    .await
            },
            async |id: &str| {
                self.operations
                    .mark_sandbox(&input.lease, id)
                    .await
                    .map_err(|_| AgentLifecycleProvisioningError::Unavailable)
            },
            || self.public_repository_allocation_enabled(input),
            || {
                let request = RepositoryRequest {
                    url: pin.url.clone(),
                    reference: Some(pin.commit.clone()),
                };
                async move { self.resolve_public_repository(&request).await }
            },
            |resolved: &RepositoryResolution| LifecyclePublicPin {
                url: &resolved.url,
                commit: &resolved.commit_sha,
            },
        )
        .await?;
        match retry {
            LifecyclePublicRetry::MissingTask => {
                return Err(AgentLifecycleProvisioningError::Unavailable);
            }
            LifecyclePublicRetry::Wait => {
                return self.wait_for_public_repository_access(caller, input).await;
            }
            LifecyclePublicRetry::Apply(recovered) => {
                if let Some(id) = recovered {
                    input.existing_sandbox_id = Some(id);
                }
            }
        }
        Self::apply_public_repository_pin(input, pin)
    }

    // formal: blocked — Use the provider's archive validator and apply only the proved pin to the original request. | layer3_adapter::public_repository_archive_url | cma_sandbox_ops::lifecycle_public_repository_rules::lifecycle_public_pin_application | lifecycle_validation::public_pin_application_uses_the_original_snapshot
    fn apply_public_repository_pin(
        input: &mut ProvisionInput,
        pin: &PublicRepositoryPin,
    ) -> Result<(), AgentLifecycleProvisioningError> {
        let archive_available =
            layer3_adapter::public_repository_archive_url(&pin.url, &pin.commit).is_some();
        let pin = lifecycle_public_pin_application(
            LifecyclePublicPin {
                url: &pin.url,
                commit: &pin.commit,
            },
            archive_available,
            input.request.repository.is_some(),
        )
        .ok_or(AgentLifecycleProvisioningError::Unavailable)?;
        let repository = input
            .request
            .repository
            .as_mut()
            .expect("matching repository");
        repository.url = pin.url.to_owned();
        repository.reference = Some(pin.commit.to_owned());
        input.behavior = LifecycleBehavior::PublicRepository;
        Ok(())
    }

    // formal: blocked — Project the complete configured image roster and apply the exact allocation rule. | OnceLock and BTreeSet | cma_sandbox_ops::lifecycle_public_repository_rules::lifecycle_public_image_allocation | lifecycle_validation::public_preflight_uses_the_exact_runtime_image_roster
    fn public_repository_allocation_enabled(&self, input: &ProvisionInput) -> bool {
        let qualified = self
            .public_repository_images
            .get()
            .map(|images| images.iter().map(String::as_str).collect::<Vec<_>>());
        lifecycle_public_image_allocation(
            self.public_repository_writer.get().copied(),
            self.managed_repository_preflight.get().copied(),
            input.runtime_image.as_deref(),
            qualified.as_deref(),
        )
    }

    // formal: blocked — Bind the original owner, Sandbox rows and cursor to the Ops page driver. | Sandbox Store pages | cma_sandbox_ops::lifecycle_public_repository::public_repository_allocation | lifecycle_validation::public_preflight_reads_owner_pages_until_end_or_duplicate
    async fn public_repository_allocation(
        &self,
        caller: &Caller,
        operation_id: &str,
    ) -> Result<Option<String>, AgentLifecycleProvisioningError> {
        use layer2_core::sandbox::{store::PageRequest, Sandbox, SandboxOrigin};

        public_repository_allocation(
            operation_id,
            AgentLifecycleProvisioningError::Conflict(
                "the operation has multiple Sandbox allocations".into(),
            ),
            async |cursor| {
                let page = PageRequest {
                    cursor,
                    ..PageRequest::default()
                };
                let result = self
                    .sandbox
                    .list_own(caller, &page)
                    .await
                    .map_err(sandbox_error)?;
                Ok((result.items, result.next))
            },
            |sandbox: &Sandbox| LifecyclePublicOwnedSandbox {
                id: sandbox.id.as_str(),
                lifecycle_operation: match &sandbox.origin {
                    SandboxOrigin::Lifecycle { operation_id } => Some(operation_id.as_str()),
                    SandboxOrigin::Manual | SandboxOrigin::Trigger { .. } => None,
                },
            },
        )
        .await
    }

    async fn resolve_public_repository(
        &self,
        request: &RepositoryRequest,
    ) -> Result<RepositoryResolution, AuthoringSourceError> {
        #[cfg(test)]
        if let Some(probe) = self.public_repository_probe.get() {
            return probe.resolve(request).await;
        }
        crate::profile_authoring::resolve_public_snapshot(request).await
    }

    async fn wait_for_public_repository_access(
        &self,
        caller: &Caller,
        input: &ProvisionInput,
    ) -> Result<(), AgentLifecycleProvisioningError> {
        self.wait_for_managed_repository_access(
            caller,
            input,
            RepositoryAccessRefusal::VerificationUnavailable,
            None,
        )
        .await
    }
}

// formal: no decision — Exhaustive projection of the Domain's original two repository scope requirements.
fn repository_requirement_view(
    requirement: RepositoryCredentialRequirement,
) -> RepositoryRequirement {
    match requirement {
        RepositoryCredentialRequirement::PublicRepositoryWrite => {
            RepositoryRequirement::PublicRepositoryWrite
        }
        RepositoryCredentialRequirement::PrivateRepositoryRead => {
            RepositoryRequirement::PrivateRepositoryRead
        }
    }
}
