use cma_sandbox_domain::ownership::OwnershipError;
use cma_sandbox_ops::agent_worker::acquisition_rules::{
    acquisition_backoff_update, AcquisitionBackoffUpdate,
};

#[test]
fn acquisition_update_keeps_the_original_sample_and_result_class() {
    use AcquisitionBackoffUpdate::*;

    assert_eq!(
        acquisition_backoff_update(&Ok(Some(1u32)), Some("before")),
        Clear
    );
    assert_eq!(
        acquisition_backoff_update(&Ok(None::<u32>), Some("before")),
        Keep
    );
    assert_eq!(
        acquisition_backoff_update(
            &Err::<Option<u32>, _>(OwnershipError::Stale),
            Some("before")
        ),
        RecordObserved("before"),
    );
    assert_eq!(
        acquisition_backoff_update(&Err::<Option<u32>, _>(OwnershipError::Stale), None::<&str>),
        ReadAfterStale,
    );
    for error in [
        OwnershipError::IncompatibleProtocol,
        OwnershipError::Invalid("fixture".into()),
        OwnershipError::Unavailable("fixture".into()),
    ] {
        assert_eq!(
            acquisition_backoff_update(&Err::<Option<u32>, _>(error), Some("before")),
            Keep
        );
    }
}

#[tokio::test(start_paused = true)]
async fn acquisition_samples_once_per_stale_attempt_and_clears_on_grant() {
    use cma_sandbox_ops::agent_worker::{
        acquisition::acquire_pending_work, acquisition_backoff::Backoff,
    };
    use layer2_core::agent_ownership::{
        test_support::MemoryOwnershipStore, AgentPlacementTarget, Member, OwnershipCoordinator,
        PROTOCOL_VERSION,
    };
    use layer2_core::sandbox::store::{AgentStore, Page, PageRequest, SandboxStoreError};
    use layer2_core::sandbox::{Agent, AgentStatus};
    use layer2_core::{AgentId, SandboxId, SubjectId};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    use std::time::Duration;
    use tokio::time::Instant;

    struct RecordingStore {
        agent: Agent,
        reads: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl AgentStore for RecordingStore {
        async fn create_agent(&self, _: Agent) -> Result<(), SandboxStoreError> {
            panic!("acquisition does not create work")
        }
        async fn get_agent(&self, id: &AgentId) -> Result<Option<Agent>, SandboxStoreError> {
            assert_eq!(id, &self.agent.id);
            self.reads.fetch_add(1, Ordering::SeqCst);
            Ok(Some(self.agent.clone()))
        }
        async fn save_agent(&self, _: u64, _: Agent) -> Result<(), SandboxStoreError> {
            panic!("acquisition does not save work")
        }
        async fn list_agents(
            &self,
            _: &SubjectId,
            _: &PageRequest,
        ) -> Result<Page<Agent>, SandboxStoreError> {
            panic!("acquisition does not scan work")
        }
    }

    let mut agent = super::retained_agent_fixture::agent_fixture();
    agent.status = AgentStatus::Starting;
    let target = AgentPlacementTarget {
        agent_id: agent.id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
    };
    let store = RecordingStore {
        agent,
        reads: AtomicUsize::new(0),
    };
    let ownership = Arc::new(MemoryOwnershipStore::default());
    let coordinator = OwnershipCoordinator::register(
        ownership.clone(),
        Member {
            instance_id: "acquisition-member".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://fixture.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 4,
        },
    )
    .await
    .unwrap();
    ownership.set_parent(target.agent_id.clone(), SandboxId("foreign".into()));
    let backoff = Backoff::default();

    for reads in [1, 2] {
        let result = acquire_pending_work(&backoff, &store, &coordinator, &target).await;
        assert!(matches!(result, Err(OwnershipError::Stale)));
        assert_eq!(store.reads.load(Ordering::SeqCst), reads);
    }
    assert!(backoff
        .cooling(Instant::now())
        .contains_key(&target.agent_id));

    ownership.set_parent(target.agent_id.clone(), target.sandbox_id.clone());
    let result = acquire_pending_work(&backoff, &store, &coordinator, &target).await;
    assert!(matches!(result, Ok(None)));
    assert_eq!(store.reads.load(Ordering::SeqCst), 3);

    tokio::time::advance(Duration::from_secs(2)).await;
    let result = acquire_pending_work(&backoff, &store, &coordinator, &target).await;
    assert!(matches!(result, Ok(Some(_))));
    assert_eq!(store.reads.load(Ordering::SeqCst), 4);
    assert!(!backoff.tracking(&target.agent_id, Instant::now()));
}
