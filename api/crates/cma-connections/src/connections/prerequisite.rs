use std::{collections::BTreeSet, sync::Arc};

use cma_auth::consent_targets::key_scope;
use layer2_core::{
    sandbox::{
        InitialServiceConnection, SandboxCredentialPrerequisite,
        SandboxCredentialPrerequisiteError, SandboxCredentialState,
    },
    trigger_domain::ServiceConnectionBroker,
    ServiceId, SubjectId,
};

use crate::prerequisite_rules::repository_probe;

pub struct ConnectionPrerequisite {
    identity: Arc<dyn SandboxCredentialPrerequisite>,
    connections: Arc<dyn ServiceConnectionBroker>,
    policy: Arc<dyn layer2_core::sandbox::SandboxPolicySource>,
    exact_github: Option<Arc<dyn crate::github::RepositoryAccess>>,
}

impl ConnectionPrerequisite {
    pub fn with_exact_github(
        mut self: Arc<Self>,
        broker: Arc<dyn crate::github::RepositoryAccess>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("connection prerequisite is configured before sharing")
            .exact_github = Some(broker);
        self
    }

    pub fn new(
        identity: Arc<dyn SandboxCredentialPrerequisite>,
        connections: Arc<dyn ServiceConnectionBroker>,
        policy: Arc<dyn layer2_core::sandbox::SandboxPolicySource>,
    ) -> Arc<Self> {
        Arc::new(Self {
            identity,
            connections,
            policy,
            exact_github: None,
        })
    }
}

#[async_trait::async_trait]
impl SandboxCredentialPrerequisite for ConnectionPrerequisite {
    // formal: blocked — Resolve the admitted credential roster, check its retained repository, then check owner and services. | Auth and connection provider | key_scope retains the exact initial pair. repository_probe orders the exact broker check before the general roster. Repository refusal skips owner and roster checks. | connections::prerequisite::tests::claimed_scope_preserves_the_exact_repository_and_roster
    async fn check_sandbox(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
    ) -> Result<(), SandboxCredentialPrerequisiteError> {
        if !sandbox.credential.source.is_managed() {
            return if crate::rules::unmanaged_prerequisite(
                sandbox.credential.validate(),
                sandbox.credential.current.is_some(),
            ) {
                Ok(())
            } else {
                Err(SandboxCredentialPrerequisiteError::SetupRequired)
            };
        }
        let (reaches, selected) = prerequisite_scope(&sandbox.credential);
        let mut services = sandbox
            .profile
            .content
            .connection_services_for_grants(&reaches);
        let repository =
            repository_probe(selected, self.exact_github.as_ref()).map_err(|_| unavailable())?;
        if let Some((initial, broker)) = repository {
            use crate::{github::GitHubRepositoryNeed, rules::RepositoryScopeRefusal};
            use layer2_core::sandbox::RepositoryCredentialRequirement;
            let need = match initial.requirement {
                RepositoryCredentialRequirement::PublicRepositoryWrite => {
                    GitHubRepositoryNeed::PublicRepositoryWrite
                }
                RepositoryCredentialRequirement::PrivateRepositoryRead => {
                    GitHubRepositoryNeed::PrivateRepositoryRead
                }
            };
            let status = broker
                .exact_github_scope_check(&sandbox.owner, &initial.selection.connection_id, need)
                .await
                .status();
            crate::rules::repository_scope_prerequisite(status, &initial.selection.service)
                .map_err(|reason| match reason {
                    RepositoryScopeRefusal::NeedsConnection(service) => {
                        SandboxCredentialPrerequisiteError::ConnectionsRequired {
                            services: vec![service.clone()],
                        }
                    }
                    RepositoryScopeRefusal::Unavailable => unavailable(),
                })?;
            let ids = services.iter().map(ServiceId::as_str).collect::<Vec<_>>();
            let mut keep =
                crate::rules::scope_service_retention(&ids, initial.selection.service.as_str())
                    .into_iter();
            services.retain(|_| keep.next().expect("one scope decision per service"));
        }
        self.check_services(&sandbox.owner, &services).await
    }

    async fn connection_services(
        &self,
        profile: &layer2_core::profiles::SandboxProfileContent,
    ) -> Result<Vec<ServiceId>, SandboxCredentialPrerequisiteError> {
        let policy = self
            .policy
            .current_sandbox_policy()
            .await
            .map_err(|_| unavailable())?;
        Ok(profile.connection_services_for_grants(
            &profile.credential_services(&policy.baseline_services),
        ))
    }

    async fn check(&self, owner: &SubjectId) -> Result<(), SandboxCredentialPrerequisiteError> {
        self.identity.check(owner).await
    }

    // formal: blocked — Read the owner authority and the exact service roster, then report missing connections in provider order. | authentication and connection provider | The original ordered sets feed same_ordered_services and prerequisite_rows_match. The original provider rows feed missing_prerequisites. | prerequisite_reports_only_missing_services_in_provider_order
    async fn check_services(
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
        let expected = services
            .iter()
            .map(ServiceId::as_str)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let actual = requirements
            .iter()
            .map(|requirement| requirement.service.as_str())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        if !crate::rules::prerequisite_rows_match(
            expected.len(),
            requirements.len(),
            crate::rules::same_ordered_services(&expected, &actual),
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

// formal: blocked — Project the stored scope, initial connection and every admitted service grant. | cross-crate Auth rule and ordered collection | The rule selects the original roster and retains the initial repository only for the exact pair. Only the legacy union is sorted and deduplicated. | connections::prerequisite::tests::claimed_scope_preserves_the_exact_repository_and_roster
fn prerequisite_scope(
    credential: &SandboxCredentialState,
) -> (Vec<ServiceId>, Option<&InitialServiceConnection>) {
    let initial = credential.source.initial_connection();
    let revision = credential.service_scope.as_ref().map(|scope| {
        let services = scope
            .services
            .iter()
            .map(ServiceId::as_str)
            .collect::<Vec<_>>();
        let connection = scope
            .connection
            .as_ref()
            .map(|selection| (selection.service.as_str(), selection.connection_id.as_str()));
        (services, connection)
    });
    let own = credential
        .reaches
        .iter()
        .map(ServiceId::as_str)
        .collect::<Vec<_>>();
    let grants = credential
        .service_grants
        .iter()
        .flat_map(|grant| &grant.services)
        .map(ServiceId::as_str)
        .collect::<Vec<_>>();
    let scope = key_scope(
        revision
            .as_ref()
            .map(|(services, selection)| (services.as_slice(), *selection)),
        initial.map(|original| {
            (
                original.selection.service.as_str(),
                original.selection.connection_id.as_str(),
            )
        }),
        &own,
        &grants,
    );
    let services = scope.services.into_iter().map(ServiceId::new);
    let roster = if scope.revised {
        services.collect()
    } else {
        services.collect::<BTreeSet<_>>().into_iter().collect()
    };
    (roster, initial.filter(|_| scope.retains_initial))
}

fn unavailable() -> SandboxCredentialPrerequisiteError {
    SandboxCredentialPrerequisiteError::Unavailable(
        "required connections could not be verified".into(),
    )
}

#[cfg(test)]
mod tests;
