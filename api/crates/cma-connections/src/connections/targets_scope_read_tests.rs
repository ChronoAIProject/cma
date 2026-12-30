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

#[tokio::test]
async fn scope_checks_service_count_and_ascii_name_boundaries_before_provenance() {
    let owner = caller(Capability::UseOwnSandboxes);
    let id = AgentId("exact-agent".into());
    let upper_boundary = (0..32)
        .map(|index| format!("Svc_{index:02}-{}", "a".repeat(121)))
        .collect::<Vec<_>>();

    for selection in [vec!["A".into()], upper_boundary.clone()] {
        let store = FailedProvenance::new(ProvenanceReadError::Missing);
        let result = resolve(&store, &UnexpectedBaseline, &owner, &id, &selection).await;
        assert_eq!(result.err(), Some(ConnectionError::NotFound));
        assert_eq!(store.reads.load(Ordering::SeqCst), 1);
    }

    let mut too_many = upper_boundary;
    too_many.push("extra".into());
    for selection in [
        vec![],
        too_many,
        vec![String::new()],
        vec!["b".repeat(129)],
        vec!["é".into()],
    ] {
        let store = FailedProvenance::new(ProvenanceReadError::Missing);
        let result = resolve(&store, &UnexpectedBaseline, &owner, &id, &selection).await;
        assert_eq!(result.err(), Some(ConnectionError::Changed));
        assert_eq!(store.reads.load(Ordering::SeqCst), 0);
    }
}
