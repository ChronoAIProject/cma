use super::*;

#[async_trait::async_trait]
impl BotInlineProfileResolver for InlineBotProfileResolver {
    async fn resolve_inline(
        &self,
        owner: &SubjectId,
        request: &CreateBot,
        delegated_credential: Option<&str>,
        key: &str,
    ) -> Result<BotProfiles, BotError> {
        let inline = request
            .inline_agent
            .as_ref()
            .ok_or_else(|| BotError::Invalid("inline agent configuration is required".into()))?;
        let thinking_effort = match inline.reasoning_effort.as_deref().unwrap_or("high") {
            "minimal" => ThinkingEffort::Minimal,
            "low" => ThinkingEffort::Low,
            "medium" => ThinkingEffort::Medium,
            "high" => ThinkingEffort::High,
            "x_high" => ThinkingEffort::XHigh,
            value => {
                return Err(BotError::Invalid(format!(
                    "unsupported reasoning effort {value}"
                )))
            }
        };
        let permission_level = match inline.permission_mode.as_deref().unwrap_or("autonomous") {
            "guarded" => PermissionLevel::Guarded,
            "autonomous" => PermissionLevel::Autonomous,
            value => {
                return Err(BotError::Invalid(format!(
                    "unsupported permission level {value}"
                )))
            }
        };
        let skills = inline
            .skills
            .iter()
            .map(|skill| {
                if skill.id.trim().is_empty() || skill.id.len() > 256 {
                    return Err(BotError::Invalid("invalid skill id".into()));
                }
                Ok(SkillRef {
                    source: SkillSource::Ornn,
                    id: layer2_core::SkillId::new(skill.id.clone()),
                    version: skill.version.clone(),
                })
            })
            .collect::<Result<Vec<_>, BotError>>()?;
        let agent_content = AgentProfileContent {
            isolated_agent: false,
            model: Some(
                inline
                    .model
                    .clone()
                    .unwrap_or_else(|| self.default_model.clone()),
            ),
            thinking_effort,
            permission_level,
            skills,
            system_prompt: inline.system_prompt.clone().unwrap_or_default(),
        };
        agent_content
            .validate()
            .map_err(|error| BotError::Invalid(error.to_string()))?;
        let runtime_image = match &request.image {
            Some(image) => Some(
                self.image_resolver
                    .resolve(
                        delegated_credential,
                        &AgentLifecycleImageReference {
                            id: image.id.clone(),
                            version: image.version.clone(),
                        },
                    )
                    .await
                    .map_err(image_error)?,
            ),
            None => None,
        };
        let capacity = match &self.database {
            Some(db) => crate::store::warm_pools_v2::selection::read(
                db,
                layer2_core::warm_pool::WarmPoolLane::Agent,
            )
            .await
            .map_err(|_| BotError::Unavailable)?
            .map_or(self.capacity, |pool| pool.capacity),
            None => self.capacity,
        };
        // Before Bot admission there are no runtime effects. A deployment
        // default/catalog change gets new immutable materialization identities;
        // already admitted Bots replay their original stored profiles upstream.
        let key = layer2_core::profiles::content_digest(&(
            key,
            &runtime_image,
            capacity,
            &agent_content,
            crate::config::REQUIRED_BASELINE_SERVICES,
        ))
        .map_err(|_| BotError::Unavailable)?;
        let agent = self
            .profiles
            .create_agent_for_owner(
                owner,
                &format!("event-gateway:{key}:agent"),
                request.name.clone(),
                "Inline Event Gateway consumer Agent configuration".into(),
                agent_content,
            )
            .await
            .map_err(profile_error)?;
        let location = match &request.repository {
            Some(repository) => WorkspaceLocation::GitRepository {
                url: repository.url.clone(),
                reference: repository.reference.clone(),
            },
            None => WorkspaceLocation::Directory {
                name: "workspace".into(),
            },
        };
        let workspace_content = WorkspaceProfileContent {
            location,
            name: if request.repository.is_some() {
                String::new()
            } else {
                "workspace".into()
            },
            setup_commands: Vec::new(),
            agent_profiles: Vec::new(),
        };
        let workspace = self
            .profiles
            .create_workspace_for_owner(
                owner,
                &format!("event-gateway:{key}:workspace"),
                format!("{} workspace", request.name),
                "Inline Event Gateway workspace".into(),
                workspace_content,
            )
            .await
            .map_err(profile_error)?;
        let sandbox_content = SandboxProfileContent {
            runtime_image,
            cpu_millis: capacity.cpu_millis,
            memory_mib: capacity.memory_mib,
            service_scopes: inline
                .permissions
                .services
                .iter()
                .cloned()
                .chain(
                    crate::config::REQUIRED_BASELINE_SERVICES
                        .iter()
                        .map(|id| (*id).to_owned()),
                )
                .map(layer2_core::ServiceId::new)
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect(),
            agent_provider: AgentProvider::Codex,
            model_access: ModelAccess::ChronoaiManaged,
            max_workspaces: 16,
            max_agents_per_workspace: 16,
            workspace_profiles: vec![WorkspaceProfileRef {
                id: workspace.profile_id.clone(),
                revision: workspace.revision,
            }],
            software_install_commands: Vec::new(),
            environment_variables: Vec::new(),
        };
        let required_services = sandbox_content.connection_services();
        let sandbox = self
            .profiles
            .create_sandbox_for_owner(
                owner,
                &format!("event-gateway:{key}:sandbox"),
                format!("{} sandbox", request.name),
                "Inline Event Gateway sandbox configuration".into(),
                sandbox_content,
            )
            .await
            .map_err(profile_error)?;
        self.connections
            .check_services(owner, &required_services)
            .await
            .map_err(|error| connection_error(error, &sandbox))?;
        Ok(BotProfiles {
            event_worker_profile: None,
            resolved_model: agent
                .content
                .model
                .clone()
                .unwrap_or_else(|| self.default_model.clone()),
            agent,
            sandbox,
            workspace,
        })
    }
}

fn image_error(error: AgentLifecycleProvisioningError) -> BotError {
    match error {
        AgentLifecycleProvisioningError::Template(error) => BotError::Invalid(error.to_string()),
        AgentLifecycleProvisioningError::Forbidden
        | AgentLifecycleProvisioningError::ImageAccessDenied => BotError::Forbidden,
        AgentLifecycleProvisioningError::SignInRequired => {
            BotError::Invalid("sign in again to authorize the selected image".into())
        }
        AgentLifecycleProvisioningError::ImageSelectionUnsupported => {
            BotError::ImageSelectionUnsupported
        }
        AgentLifecycleProvisioningError::Invalid(error)
        | AgentLifecycleProvisioningError::DesktopUnsupported(error)
        | AgentLifecycleProvisioningError::Conflict(error) => BotError::Invalid(error),
        AgentLifecycleProvisioningError::SandboxLimitReached { .. }
        | AgentLifecycleProvisioningError::AdmissionPaused
        | AgentLifecycleProvisioningError::HomeCapacity
        | AgentLifecycleProvisioningError::ConnectionRequired { .. }
        | AgentLifecycleProvisioningError::RepositoryAccessRequired { .. }
        | AgentLifecycleProvisioningError::Unavailable => BotError::Unavailable,
    }
}

fn connection_error(
    error: SandboxCredentialPrerequisiteError,
    sandbox: &layer2_core::profiles::SandboxProfileRevision,
) -> BotError {
    match error {
        SandboxCredentialPrerequisiteError::ConnectionsRequired { services } => {
            BotError::ConnectionRequired {
                services: services
                    .into_iter()
                    .map(|service| service.to_string())
                    .collect(),
                connection_target: serde_json::json!({
                    "type": "sandbox_profile",
                    "profile": {
                        "id": sandbox.profile_id.to_string(),
                        "revision": sandbox.revision,
                    },
                }),
            }
        }
        SandboxCredentialPrerequisiteError::SetupRequired => BotError::ConnectionRequired {
            services: vec!["cma-credentials".into()],
            connection_target: serde_json::json!({
                "type": "sandbox_profile",
                "profile": {
                    "id": sandbox.profile_id.to_string(),
                    "revision": sandbox.revision,
                },
            }),
        },
        SandboxCredentialPrerequisiteError::Unavailable(_) => BotError::Unavailable,
    }
}

fn profile_error(error: layer2_core::profiles::ProfileCreationError) -> BotError {
    match error {
        layer2_core::profiles::ProfileCreationError::Forbidden => BotError::Forbidden,
        layer2_core::profiles::ProfileCreationError::Conflict => BotError::Conflict,
        layer2_core::profiles::ProfileCreationError::Invalid(error) => {
            BotError::Invalid(error.to_string())
        }
        layer2_core::profiles::ProfileCreationError::Store(_) => BotError::Unavailable,
    }
}
