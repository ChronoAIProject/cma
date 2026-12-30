use std::{collections::BTreeSet, sync::Arc};

use cma_sandbox_domain::SandboxCredentialPrerequisiteError;
use cma_types::{ServiceId, SubjectId};
use layer2_core::trigger_domain::ServiceConnectionBroker;

use crate::github::{GitHubRepositoryNeed, RepositoryAccess};

/// Owner-selected repository connection and the exact scope to check.
pub struct SelectedRepositoryRequirement<'a> {
    pub service: &'a ServiceId,
    pub connection_id: &'a str,
    pub operation: GitHubRepositoryNeed,
}

/// Credential facts resolved by the application from the Sandbox model.
pub enum SandboxPrerequisiteFacts<'a> {
    Unmanaged {
        credential_valid: bool,
        has_current_credential: bool,
    },
    Managed {
        services: Vec<ServiceId>,
        repository: Option<SelectedRepositoryRequirement<'a>>,
    },
}

/// Check the owner's renewable identity authority before verifying connections.
#[async_trait::async_trait]
pub trait ConnectionIdentityPrerequisite: Send + Sync {
    async fn check_identity(
        &self,
        owner: &SubjectId,
    ) -> Result<(), SandboxCredentialPrerequisiteError>;
}

pub struct ConnectionPrerequisite {
    identity: Arc<dyn ConnectionIdentityPrerequisite>,
    connections: Arc<dyn ServiceConnectionBroker>,
    exact_github: Option<Arc<dyn RepositoryAccess>>,
}

impl ConnectionPrerequisite {
    pub fn with_exact_github(mut self: Arc<Self>, broker: Arc<dyn RepositoryAccess>) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("connection prerequisite is configured before sharing")
            .exact_github = Some(broker);
        self
    }

    // formal: no decision — Carry the supplied identity and connection authorities.
    pub fn new(
        identity: Arc<dyn ConnectionIdentityPrerequisite>,
        connections: Arc<dyn ServiceConnectionBroker>,
    ) -> Arc<Self> {
        Arc::new(Self {
            identity,
            connections,
            exact_github: None,
        })
    }

    // formal: blocked — Async RepositoryAccess and identity reads supply observations to the verified prerequisite rules. | prerequisite_checks_the_selected_scope_before_identity_or_generic_services
    pub async fn check_sandbox(
        &self,
        owner: &SubjectId,
        facts: SandboxPrerequisiteFacts<'_>,
    ) -> Result<(), SandboxCredentialPrerequisiteError> {
        let (mut services, repository) = match facts {
            SandboxPrerequisiteFacts::Unmanaged {
                credential_valid,
                has_current_credential,
            } => {
                return if crate::rules::unmanaged_prerequisite(
                    credential_valid,
                    has_current_credential,
                ) {
                    Ok(())
                } else {
                    Err(SandboxCredentialPrerequisiteError::SetupRequired)
                };
            }
            SandboxPrerequisiteFacts::Managed {
                services,
                repository,
            } => (services, repository),
        };
        if let Some(initial) = repository {
            use crate::rules::RepositoryScopeRefusal;
            let broker = self.exact_github.as_ref().ok_or_else(unavailable)?;
            let status = broker
                .exact_github_scope_check(owner, initial.connection_id, initial.operation)
                .await
                .status();
            crate::rules::repository_scope_prerequisite(status, initial.service).map_err(
                |reason| match reason {
                    RepositoryScopeRefusal::NeedsConnection(service) => {
                        SandboxCredentialPrerequisiteError::ConnectionsRequired {
                            services: vec![service.clone()],
                        }
                    }
                    RepositoryScopeRefusal::Unavailable => unavailable(),
                },
            )?;
            let ids = services.iter().map(ServiceId::as_str).collect::<Vec<_>>();
            let mut keep =
                crate::rules::scope_service_retention(&ids, initial.service.as_str()).into_iter();
            services.retain(|_| keep.next().expect("one scope decision per service"));
        }
        self.check_services(owner, &services).await
    }

    // formal: no decision — Return the identity authority's result for this owner.
    pub async fn check(&self, owner: &SubjectId) -> Result<(), SandboxCredentialPrerequisiteError> {
        self.identity.check_identity(owner).await
    }

    // formal: blocked — Async identity and broker calls supply the ordered requirements to the checked row and missing-service rules. | prerequisite_reports_only_missing_services_in_provider_order
    pub async fn check_services(
        &self,
        owner: &SubjectId,
        services: &[ServiceId],
    ) -> Result<(), SandboxCredentialPrerequisiteError> {
        self.check(owner).await.inspect_err(|error| {
            let error_kind = match error {
                SandboxCredentialPrerequisiteError::SetupRequired => "credential_setup_required",
                SandboxCredentialPrerequisiteError::ConnectionsRequired { .. } => {
                    "connections_required"
                }
                SandboxCredentialPrerequisiteError::Unavailable(_) => "identity_unavailable",
            };
            tracing::warn!(boundary = "owner_credentials", error_kind,
                owner_id = %owner.as_str().chars().take(128).collect::<String>(),
                "Sandbox owner credential prerequisite failed");
        })?;
        let requirements = self
            .connections
            .requirements(owner, services)
            .await
            .map_err(|_| {
                tracing::warn!(boundary = "service_connections", error_kind = "connection_lookup_unavailable",
                    owner_id = %owner.as_str().chars().take(128).collect::<String>(),
                    "Sandbox connection prerequisite failed");
                unavailable()
            })?;
        let expected = services.iter().collect::<BTreeSet<_>>();
        let actual = requirements
            .iter()
            .map(|requirement| &requirement.service)
            .collect::<BTreeSet<_>>();
        if !crate::rules::prerequisite_rows_match(
            expected.len(),
            requirements.len(),
            expected == actual,
        ) {
            tracing::warn!(boundary = "service_connections", error_kind = "connection_set_mismatch",
                owner_id = %owner.as_str().chars().take(128).collect::<String>(),
                "Sandbox connection prerequisite failed");
            return Err(unavailable());
        }
        let observed = requirements
            .iter()
            .map(|row| (&row.service, row.needs_connection()))
            .collect::<Vec<_>>();
        let missing = crate::rules::missing_prerequisites(&observed);
        if missing.is_empty() {
            Ok(())
        } else {
            Err(SandboxCredentialPrerequisiteError::ConnectionsRequired {
                services: missing.into_iter().cloned().collect(),
            })
        }
    }
}

fn unavailable() -> SandboxCredentialPrerequisiteError {
    SandboxCredentialPrerequisiteError::Unavailable(
        "required connections could not be verified".into(),
    )
}
