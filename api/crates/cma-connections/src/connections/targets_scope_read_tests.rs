use std::sync::atomic::{AtomicUsize, Ordering};

use super::resolve;
use crate::{
    ConnectionBaselineLookup, ConnectionError, ConnectionProvenanceFacts,
    ConnectionProvenanceLookup, ProvenanceReadError,
};
use cma_types::{AgentId, Authorization, Caller, Capability, ServiceId, SubjectId};

struct FailedProvenance {
    reads: AtomicUsize,
    error: ProvenanceReadError,
}

impl FailedProvenance {
    fn new(error: ProvenanceReadError) -> Self {
        Self {
            reads: AtomicUsize::new(0),
            error,
        }
    }
}

#[async_trait::async_trait]
impl ConnectionProvenanceLookup for FailedProvenance {
    async fn agent_provenance(
        &self,
        id: &AgentId,
    ) -> Result<ConnectionProvenanceFacts, ProvenanceReadError> {
        assert_eq!(id.0, "exact-agent");
        self.reads.fetch_add(1, Ordering::SeqCst);
        Err(self.error)
    }
}

struct UnexpectedBaseline;

#[async_trait::async_trait]
impl ConnectionBaselineLookup for UnexpectedBaseline {
    async fn baseline_services(&self) -> Result<Vec<ServiceId>, ConnectionError> {
        panic!("refused scope requests must not read baseline grants")
    }
}

fn caller(capability: Capability) -> Caller {
    Caller {
        subject: SubjectId::new("scope-owner"),
        authorization: Authorization::new([capability]),
    }
}

#[tokio::test]
async fn scope_checks_capability_and_selection_before_reading_provenance() {
    let store = FailedProvenance::new(ProvenanceReadError::Missing);
    let id = AgentId("exact-agent".into());
    let rejected = resolve(
        &store,
        &UnexpectedBaseline,
        &caller(Capability::CreateSandbox),
        &id,
        &[],
    )
    .await;
    assert_eq!(rejected.err(), Some(ConnectionError::Forbidden));

    for services in [vec!["bad/slug".into()], vec!["api-scope".into(); 2]] {
        let rejected = resolve(
            &store,
            &UnexpectedBaseline,
            &caller(Capability::UseOwnSandboxes),
            &id,
            &services,
        )
        .await;
        assert_eq!(rejected.err(), Some(ConnectionError::Changed));
    }
    assert_eq!(store.reads.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn scope_distinguishes_missing_provenance_from_read_failures_before_loading_baseline() {
    for (error, expected) in [
        (ProvenanceReadError::Missing, ConnectionError::NotFound),
        (
            ProvenanceReadError::InvalidCreation,
            ConnectionError::NotFound,
        ),
        (
            ProvenanceReadError::Unavailable,
            ConnectionError::Unavailable,
        ),
    ] {
        let store = FailedProvenance::new(error);
        let rejected = resolve(
            &store,
            &UnexpectedBaseline,
            &caller(Capability::UseOwnSandboxes),
            &AgentId("exact-agent".into()),
            &["api-scope".into()],
        )
        .await;
        assert_eq!(rejected.err(), Some(expected));
        assert_eq!(store.reads.load(Ordering::SeqCst), 1);
    }
}

struct ScopeContent(std::sync::Arc<AtomicUsize>);

impl crate::ConnectionScopeContent for ScopeContent {
    fn services_for_grants(&self, grants: &[ServiceId]) -> Vec<ServiceId> {
        assert_eq!(self.0.fetch_add(1, Ordering::SeqCst), 0);
        assert_eq!(
            grants,
            [
                ServiceId::new("api-baseline"),
                ServiceId::new("api-selected")
            ]
        );
        grants.to_vec()
    }

    fn binding_observations(
        &self,
    ) -> (
        crate::RepositoryBindingObservations,
        Option<crate::ConnectionBindingSelection>,
    ) {
        assert_eq!(self.0.fetch_add(1, Ordering::SeqCst), 1);
        (
            crate::RepositoryBindingObservations {
                runtime_generation: Some(7),
                scope_runtime_matches: None,
                operation_in_flight: false,
                sandbox_valid: true,
                credential_valid: true,
                delivered: true,
                pending: false,
                current_generation: Some(9),
                generation_floor: 8,
                key_generation: 9,
            },
            None,
        )
    }
}

struct BoundProvenance {
    creation_owner: &'static str,
    content_reads: std::sync::Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl ConnectionProvenanceLookup for BoundProvenance {
    async fn agent_provenance(
        &self,
        id: &AgentId,
    ) -> Result<ConnectionProvenanceFacts, ProvenanceReadError> {
        use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
        use cma_types::SandboxId;

        assert_eq!(id.0, "exact-agent");
        let sandbox = SandboxId("retained-sandbox".into());
        Ok(ConnectionProvenanceFacts {
            person_owner: Some(SubjectId::new(self.creation_owner)),
            agent: crate::ConnectionAgentFacts {
                owner: SubjectId::new("scope-owner"),
                sandbox: sandbox.clone(),
                status: AgentStatus::Ready,
            },
            agent_stopping: false,
            agent_runtime_generation: Some(7),
            sandbox: crate::ConnectionScopeSandbox {
                id: sandbox,
                owner: SubjectId::new("scope-owner"),
                status: SandboxStatus::Active,
                source: crate::ConnectionCredentialKind::Managed,
                content: Box::new(ScopeContent(self.content_reads.clone())),
            },
        })
    }
}

struct RequiredBaseline;

#[async_trait::async_trait]
impl ConnectionBaselineLookup for RequiredBaseline {
    async fn baseline_services(&self) -> Result<Vec<ServiceId>, ConnectionError> {
        Ok(vec![ServiceId::new("api-baseline")])
    }
}

#[tokio::test]
async fn scope_reads_binding_only_after_owner_and_baseline_acceptance() {
    let content_reads = std::sync::Arc::new(AtomicUsize::new(0));
    let foreign = BoundProvenance {
        creation_owner: "foreign-owner",
        content_reads: content_reads.clone(),
    };
    let owner = BoundProvenance {
        creation_owner: "scope-owner",
        content_reads: content_reads.clone(),
    };
    let caller = caller(Capability::UseOwnSandboxes);
    let id = AgentId("exact-agent".into());

    let result = resolve(
        &foreign,
        &UnexpectedBaseline,
        &caller,
        &id,
        &["api-selected".into()],
    )
    .await;
    assert_eq!(result.err(), Some(ConnectionError::NotFound));
    let result = resolve(
        &owner,
        &RequiredBaseline,
        &caller,
        &id,
        &["api-selected".into()],
    )
    .await;
    assert_eq!(result.err(), Some(ConnectionError::Changed));
    assert_eq!(content_reads.load(Ordering::SeqCst), 0);

    let target = resolve(
        &owner,
        &RequiredBaseline,
        &caller,
        &id,
        &["api-selected".into(), "api-baseline".into()],
    )
    .await
    .unwrap();
    assert_eq!(
        target.services,
        [
            ServiceId::new("api-baseline"),
            ServiceId::new("api-selected")
        ]
    );
    assert_eq!(
        serde_json::to_value(target.binding).unwrap(),
        serde_json::json!({"state": "unselected"})
    );
    assert_eq!(content_reads.load(Ordering::SeqCst), 2);
}
