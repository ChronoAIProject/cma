use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use cma_connections::{
    github::{
        GitHubAssessment, GitHubRepositoryNeed, RepositoryAccess, RepositoryInventory,
        RepositoryScopeEvidence, RepositoryScopeStatus,
    },
    ConnectionIdentityPrerequisite, ConnectionPrerequisite, SandboxPrerequisiteFacts,
    SelectedRepositoryRequirement,
};
use cma_types::{ServiceId, SubjectId};
use layer2_core::{
    sandbox::SandboxCredentialPrerequisiteError,
    trigger_domain::{
        BrokerHandoff, BrokerHandoffState, ServiceConnectionBroker, ServiceConnectionError,
        ServiceRequirement, ServiceRequirementState,
    },
};
use serde_json::value::RawValue;

enum Effect {
    ExactScope(RepositoryScopeStatus),
    Identity(Result<(), SandboxCredentialPrerequisiteError>),
    Requirements,
    ProviderRows {
        requested: Vec<ServiceId>,
        rows: Vec<ServiceRequirement>,
    },
}

struct Script(Mutex<VecDeque<Effect>>);

impl Script {
    fn next(&self) -> Effect {
        self.0
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected prerequisite read")
    }
}

#[async_trait::async_trait]
impl RepositoryAccess for Script {
    async fn github_connections(
        &self,
        _: &SubjectId,
        _: bool,
    ) -> Option<Box<dyn RepositoryInventory>> {
        panic!("checking the selected connection cannot enumerate the inventory")
    }

    async fn exact_github_scope_check(
        &self,
        owner: &SubjectId,
        connection_id: &str,
        need: GitHubRepositoryNeed,
    ) -> Box<dyn RepositoryScopeEvidence> {
        assert_eq!(owner.as_str(), "owner");
        assert_eq!(connection_id, "selected-connection");
        assert_eq!(need, GitHubRepositoryNeed::PrivateRepositoryRead);
        match self.next() {
            Effect::ExactScope(status) => Box::new(ScopeEvidence(Mutex::new(Some(status)))),
            _ => panic!("exact scope checked out of order"),
        }
    }
}

struct ScopeEvidence(Mutex<Option<RepositoryScopeStatus>>);

impl RepositoryScopeEvidence for ScopeEvidence {
    fn status(&self) -> RepositoryScopeStatus {
        self.0
            .lock()
            .unwrap()
            .take()
            .expect("scope status read twice")
    }

    fn report(&self, _: GitHubRepositoryNeed) -> Box<RawValue> {
        panic!("prerequisites only inspect the scope status")
    }

    fn assessment(&self, _: &str, _: GitHubRepositoryNeed, _: String) -> Option<GitHubAssessment> {
        panic!("prerequisites only inspect the scope status")
    }
}

#[async_trait::async_trait]
impl ConnectionIdentityPrerequisite for Script {
    async fn check_identity(
        &self,
        owner: &SubjectId,
    ) -> Result<(), SandboxCredentialPrerequisiteError> {
        assert_eq!(owner.as_str(), "owner");
        match self.next() {
            Effect::Identity(result) => result,
            _ => panic!("identity checked out of order"),
        }
    }
}

#[async_trait::async_trait]
impl ServiceConnectionBroker for Script {
    async fn requirements(
        &self,
        owner: &SubjectId,
        services: &[ServiceId],
    ) -> Result<Vec<ServiceRequirement>, ServiceConnectionError> {
        assert_eq!(owner.as_str(), "owner");
        match self.next() {
            Effect::Requirements => {}
            Effect::ProviderRows { requested, rows } => {
                assert_eq!(services, requested);
                return Ok(rows);
            }
            _ => panic!("provider checked out of order"),
        }
        assert_eq!(services, ["before", "after"].map(ServiceId::new));
        Ok(vec![
            ServiceRequirement {
                service: ServiceId::new("after"),
                state: ServiceRequirementState::Inactive,
            },
            ServiceRequirement {
                service: ServiceId::new("before"),
                state: ServiceRequirementState::Satisfied,
            },
        ])
    }

    async fn create_handoff(
        &self,
        _: &SubjectId,
        _: &ServiceId,
        _: &str,
    ) -> Result<BrokerHandoff, ServiceConnectionError> {
        panic!("checking prerequisites cannot create consent")
    }

    async fn handoff_state(
        &self,
        _: &SubjectId,
        _: &str,
        _: &ServiceId,
    ) -> Result<BrokerHandoffState, ServiceConnectionError> {
        panic!("checking prerequisites cannot poll consent")
    }
}

async fn check(
    facts: SandboxPrerequisiteFacts<'_>,
    effects: impl IntoIterator<Item = Effect>,
) -> Result<(), SandboxCredentialPrerequisiteError> {
    let script = Arc::new(Script(Mutex::new(effects.into_iter().collect())));
    let prerequisite = ConnectionPrerequisite::new(script.clone(), script.clone())
        .with_exact_github(script.clone());
    let result = prerequisite
        .check_sandbox(&SubjectId::new("owner"), facts)
        .await;
    assert!(
        script.0.lock().unwrap().is_empty(),
        "required prerequisite read omitted"
    );
    result
}

#[tokio::test]
async fn prerequisite_checks_the_selected_scope_before_identity_or_generic_services() {
    let service = ServiceId::new("api-github");
    let facts = || SandboxPrerequisiteFacts::Managed {
        services: ["before", "api-github", "after"]
            .map(ServiceId::new)
            .to_vec(),
        repository: Some(SelectedRepositoryRequirement {
            service: &service,
            connection_id: "selected-connection",
            operation: GitHubRepositoryNeed::PrivateRepositoryRead,
        }),
    };

    let no_repository_broker = Arc::new(Script(Mutex::new(VecDeque::new())));
    let prerequisite =
        ConnectionPrerequisite::new(no_repository_broker.clone(), no_repository_broker);
    assert_eq!(
        prerequisite
            .check_sandbox(&SubjectId::new("owner"), facts())
            .await,
        Err(SandboxCredentialPrerequisiteError::Unavailable(
            "required connections could not be verified".into(),
        ))
    );
    assert_eq!(
        check(
            facts(),
            [Effect::ExactScope(RepositoryScopeStatus::NeedsConnection)]
        )
        .await,
        Err(SandboxCredentialPrerequisiteError::ConnectionsRequired {
            services: vec![service.clone()],
        })
    );
    assert_eq!(
        check(
            facts(),
            [Effect::ExactScope(RepositoryScopeStatus::Unavailable)]
        )
        .await,
        Err(SandboxCredentialPrerequisiteError::Unavailable(
            "required connections could not be verified".into(),
        ))
    );
    assert_eq!(
        check(
            facts(),
            [
                Effect::ExactScope(RepositoryScopeStatus::Satisfied),
                Effect::Identity(Err(SandboxCredentialPrerequisiteError::SetupRequired)),
            ]
        )
        .await,
        Err(SandboxCredentialPrerequisiteError::SetupRequired)
    );
    assert_eq!(
        check(
            facts(),
            [
                Effect::ExactScope(RepositoryScopeStatus::Satisfied),
                Effect::Identity(Ok(())),
                Effect::Requirements,
            ]
        )
        .await,
        Err(SandboxCredentialPrerequisiteError::ConnectionsRequired {
            services: vec![ServiceId::new("after")],
        })
    );
}

#[tokio::test]
async fn prerequisite_without_a_selected_repository_checks_identity_then_services() {
    let facts = SandboxPrerequisiteFacts::Managed {
        services: ["before", "after"].map(ServiceId::new).to_vec(),
        repository: None,
    };
    assert_eq!(
        check(facts, [Effect::Identity(Ok(())), Effect::Requirements]).await,
        Err(SandboxCredentialPrerequisiteError::ConnectionsRequired {
            services: vec![ServiceId::new("after")],
        })
    );
}

#[tokio::test]
async fn prerequisite_requires_one_provider_row_per_distinct_requested_service() {
    let unavailable = Err(SandboxCredentialPrerequisiteError::Unavailable(
        "required connections could not be verified".into(),
    ));
    let cases: &[(&[&str], &[&str], _)] = &[
        (&[], &[], Ok(())),
        (&["before", "after", "before"], &["after", "before"], Ok(())),
        (&["before", "after"], &["before"], unavailable.clone()),
        (
            &["before", "after"],
            &["before", "foreign"],
            unavailable.clone(),
        ),
        (
            &["before", "after"],
            &["before", "before"],
            unavailable.clone(),
        ),
        (
            &["before", "after"],
            &["before", "after", "after"],
            unavailable,
        ),
    ];
    for (requested, reported, expected) in cases {
        let requested: Vec<_> = requested.iter().map(|id| ServiceId::new(*id)).collect();
        let rows = reported
            .iter()
            .map(|id| ServiceRequirement {
                service: ServiceId::new(*id),
                state: ServiceRequirementState::Satisfied,
            })
            .collect();
        let facts = SandboxPrerequisiteFacts::Managed {
            services: requested.clone(),
            repository: None,
        };
        assert_eq!(
            check(
                facts,
                [
                    Effect::Identity(Ok(())),
                    Effect::ProviderRows { requested, rows }
                ],
            )
            .await,
            *expected,
        );
    }
}

#[tokio::test]
async fn unmanaged_prerequisite_requires_a_valid_current_credential_without_reads() {
    for (valid, present, expected) in [
        (true, true, Ok(())),
        (
            true,
            false,
            Err(SandboxCredentialPrerequisiteError::SetupRequired),
        ),
        (
            false,
            true,
            Err(SandboxCredentialPrerequisiteError::SetupRequired),
        ),
        (
            false,
            false,
            Err(SandboxCredentialPrerequisiteError::SetupRequired),
        ),
    ] {
        assert_eq!(
            check(
                SandboxPrerequisiteFacts::Unmanaged {
                    credential_valid: valid,
                    has_current_credential: present,
                },
                []
            )
            .await,
            expected
        );
    }
}
#[test]
fn sandbox_prerequisite_error_preserves_public_codes_and_messages() {
    let cases = [
        (
            SandboxCredentialPrerequisiteError::SetupRequired,
            "sandbox_credential_setup_required",
            "renewable Sandbox credential setup is required",
        ),
        (
            SandboxCredentialPrerequisiteError::ConnectionsRequired {
                services: ["api-first", "api-second"].map(ServiceId::new).to_vec(),
            },
            "connections_required",
            "required connections have not been verified",
        ),
        (
            SandboxCredentialPrerequisiteError::Unavailable("provider timed out".into()),
            "connection_unavailable",
            "Sandbox credential prerequisite unavailable: provider timed out",
        ),
    ];
    for (error, code, message) in cases {
        let shared: &cma_sandbox_domain::SandboxCredentialPrerequisiteError = &error;
        assert_eq!(shared.code(), code);
        assert_eq!(error.to_string(), message);
    }
}
