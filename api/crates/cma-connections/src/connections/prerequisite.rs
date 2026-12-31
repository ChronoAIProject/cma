use std::sync::Arc;

use cma_types::{ServiceId, SubjectId};

use layer2_core::{
    sandbox::{
        SandboxCredentialPrerequisite, SandboxCredentialPrerequisiteError, SandboxCredentialSource,
    },
    trigger_domain::ServiceConnectionBroker,
};

/// The original repository requirement retained in the Sandbox credential.
pub struct InitialRepositoryRequirement<'a> {
    pub service: &'a ServiceId,
    pub connection_id: &'a str,
    pub operation: crate::github::GitHubRepositoryNeed,
}

/// Domain observations used by the Connections prerequisite.
pub enum SandboxPrerequisiteFacts<'a> {
    Unmanaged {
        credential_valid: bool,
        has_current_credential: bool,
    },
    Managed {
        services: Vec<ServiceId>,
        initial: Option<InitialRepositoryRequirement<'a>>,
        selected: Option<(&'a ServiceId, &'a str)>,
    },
}

pub struct ConnectionPrerequisite {
    identity: Arc<dyn SandboxCredentialPrerequisite>,
    connections: Arc<dyn ServiceConnectionBroker>,
    exact_github: Option<Arc<dyn crate::github::RepositoryAccess>>,
}

impl ConnectionPrerequisite {
    // formal: no decision — Install the supplied GitHub port on the uniquely owned startup configuration.
    pub fn with_exact_github(
        mut self: Arc<Self>,
        broker: Arc<dyn crate::github::RepositoryAccess>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("connection prerequisite is configured before sharing")
            .exact_github = Some(broker);
        self
    }

    // formal: no decision — Carry the supplied identity and connection ports into the owner check.
    pub fn new(
        identity: Arc<dyn SandboxCredentialPrerequisite>,
        connections: Arc<dyn ServiceConnectionBroker>,
    ) -> Arc<Self> {
        Arc::new(Self {
            identity,
            connections,
            exact_github: None,
        })
    }

    // formal: core — Check the original initial and current repository observations before requesting exact scope, identity or provider services. | rules::optional_initial_repository_selection
    pub async fn check_sandbox(
        &self,
        owner: &SubjectId,
        facts: SandboxPrerequisiteFacts<'_>,
    ) -> Result<(), SandboxCredentialPrerequisiteError> {
        let (mut services, initial, selected) = match facts {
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
                initial,
                selected,
            } => (services, initial, selected),
        };
        let initial = initial.as_ref().map(|requirement| {
            (
                requirement.service.as_str(),
                requirement.connection_id,
                requirement,
            )
        });
        let selected = selected.map(|(service, connection)| (service.as_str(), connection));
        if let Some(initial) =
            crate::rules::optional_initial_repository_selection(initial, selected)
        {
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

    // formal: core — Preserve the original loaded policy or its existing prerequisite refusal. | rules::connection_policy_read
    pub fn policy_result<P, E>(
        policy: Result<P, E>,
    ) -> Result<P, SandboxCredentialPrerequisiteError> {
        crate::rules::connection_policy_read(policy).ok_or_else(unavailable)
    }

    // formal: no decision — Forward the unchanged owner and the identity port result.
    pub async fn check(&self, owner: &SubjectId) -> Result<(), SandboxCredentialPrerequisiteError> {
        self.identity.check(owner).await
    }

    // formal: core — Check the exact provider row set against the requested service IDs before retaining missing rows in provider order. | rules::prerequisite_rows_match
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
        let expected = services.iter().map(ServiceId::as_str).collect::<Vec<_>>();
        let actual = requirements
            .iter()
            .map(|requirement| requirement.service.as_str())
            .collect::<Vec<_>>();
        if !crate::rules::prerequisite_rows_match(&expected, &actual) {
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

// formal: no decision — Construct the fixed failure returned when service requirements cannot be checked.
fn unavailable() -> SandboxCredentialPrerequisiteError {
    SandboxCredentialPrerequisiteError::Unavailable(
        "required connections could not be verified".into(),
    )
}

// formal: no decision — Carry the observed source variant without interpreting its payload.
pub(super) fn credential_kind(
    source: &SandboxCredentialSource,
) -> crate::rules::ConnectionCredentialKind {
    use crate::rules::ConnectionCredentialKind;
    match source {
        SandboxCredentialSource::Managed => ConnectionCredentialKind::Managed,
        SandboxCredentialSource::ManagedConnection { .. } => {
            ConnectionCredentialKind::ManagedConnection
        }
        SandboxCredentialSource::Provided { .. } => ConnectionCredentialKind::Provided,
        SandboxCredentialSource::Binding { .. } => ConnectionCredentialKind::Binding,
    }
}
