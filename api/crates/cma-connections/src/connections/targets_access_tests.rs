use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use cma_types::{AgentId, Authorization};
use layer2_core::profiles::InMemoryProfileStore;

use super::{
    launch_tests::UnusedLaunchLookup, profile_tests::PolicyReads, Caller, Capability,
    ConnectionError, ConnectionTarget, ConnectionTargets, ServiceId, StoredConnectionTargets,
    SubjectId,
};

use crate::connections::target_resources::tests::Lookup;
use crate::{
    AccessRequestReadError, ConnectionAccessRequestLookup, ConnectionProvenanceFacts,
    ConnectionProvenanceLookup, ProvenanceReadError,
};

pub(super) struct UnusedAccessRequests;

#[async_trait::async_trait]
impl ConnectionAccessRequestLookup for UnusedAccessRequests {
    async fn access_request_services(
        &self,
        _: &SubjectId,
        _: &str,
    ) -> Result<Vec<ServiceId>, AccessRequestReadError> {
        panic!("unexpected access request read")
    }
}

struct AccessRequests {
    reads: AtomicUsize,
    result: Result<Vec<ServiceId>, AccessRequestReadError>,
}

pub(super) struct UnusedProvenance;

#[async_trait::async_trait]
impl ConnectionProvenanceLookup for UnusedProvenance {
    async fn agent_provenance(
        &self,
        _: &AgentId,
    ) -> Result<ConnectionProvenanceFacts, ProvenanceReadError> {
        panic!("unexpected Agent provenance read")
    }
}

#[async_trait::async_trait]
impl ConnectionAccessRequestLookup for AccessRequests {
    async fn access_request_services(
        &self,
        owner: &SubjectId,
        id: &str,
    ) -> Result<Vec<ServiceId>, AccessRequestReadError> {
        assert_eq!(owner.as_str(), "request-owner");
        assert_eq!(id, "exact-request");
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.result.clone()
    }
}

async fn services(
    capability: Capability,
    result: Result<Vec<ServiceId>, AccessRequestReadError>,
    expected_reads: usize,
) -> Result<Vec<ServiceId>, ConnectionError> {
    let requests = Arc::new(AccessRequests {
        reads: AtomicUsize::new(0),
        result,
    });
    let targets = StoredConnectionTargets {
        provenance: Arc::new(UnusedProvenance),
        access_requests: requests.clone(),
        resources: Arc::new(Lookup::new([])),
        sandbox_profiles: Arc::new(InMemoryProfileStore::default()),
        launches: Arc::new(UnusedLaunchLookup),
        baseline: Arc::new(PolicyReads::default()),
    };
    let result = targets
        .services(
            &Caller {
                subject: SubjectId::new("request-owner"),
                authorization: Authorization::new([capability]),
            },
            &ConnectionTarget::AgentAccessRequest {
                id: "exact-request".into(),
            },
        )
        .await;
    assert_eq!(requests.reads.load(Ordering::SeqCst), expected_reads);
    result
}

#[tokio::test]
async fn access_request_checks_capability_before_reading_and_keeps_service_order() {
    let approved = vec![ServiceId::new("api-z"), ServiceId::new("api-a")];
    assert_eq!(
        services(Capability::CreateSandbox, Ok(approved.clone()), 0).await,
        Err(ConnectionError::Forbidden)
    );
    assert_eq!(
        services(Capability::UseOwnSandboxes, Ok(approved.clone()), 1).await,
        Ok(approved)
    );
}

#[tokio::test]
async fn access_request_preserves_each_refusal_at_the_browser_boundary() {
    use AccessRequestReadError as Store;
    use ConnectionError as Browser;

    for (failure, expected) in [
        (Store::NotFound, Browser::NotFound),
        (Store::Conflict, Browser::Changed),
        (Store::Forbidden, Browser::Forbidden),
        (Store::AccountDeletionInProgress, Browser::Unavailable),
        (Store::OwnerAuthorityRequired, Browser::Unavailable),
        (Store::ServiceConnectionRequired, Browser::Unavailable),
        (Store::Invalid, Browser::Unavailable),
        (Store::StaleGithubApproval, Browser::Unavailable),
        (Store::CatalogUnlisted, Browser::Unavailable),
        (Store::CatalogChanged, Browser::Unavailable),
        (Store::CatalogSlugCollision, Browser::Unavailable),
        (Store::CatalogUnavailable, Browser::Unavailable),
        (Store::Unavailable, Browser::Unavailable),
    ] {
        assert_eq!(
            services(Capability::UseOwnSandboxes, Err(failure), 1).await,
            Err(expected)
        );
    }
}
