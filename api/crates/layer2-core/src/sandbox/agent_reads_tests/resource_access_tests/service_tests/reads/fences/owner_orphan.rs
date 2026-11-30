use super::*;

struct OrphanStore {
    original: Agent,
    healthy: ResourceAccessSnapshot,
    first_reads: AtomicUsize,
    proofs: AtomicUsize,
    strict_reads: AtomicUsize,
    proof: Result<bool, ResourceAccessStoreError>,
}

#[async_trait::async_trait]
impl ResourceAccessStore for OrphanStore {
    async fn resource_access_snapshot(
        &self,
        _: &ResourceTarget,
    ) -> Result<ResourceAccessSnapshot, ResourceAccessStoreError> {
        self.strict_reads.fetch_add(1, Ordering::SeqCst);
        Ok(self.healthy.clone())
    }

    async fn agent_projection_snapshot(
        &self,
        _: &ResourceTarget,
    ) -> Result<ResourceAccessSnapshot, ResourceAccessStoreError> {
        match self.first_reads.fetch_add(1, Ordering::SeqCst) {
            0 => Err(ResourceAccessStoreError::AgentSandboxAbsent(Box::new(
                self.original.clone(),
            ))),
            _ => Ok(self.healthy.clone()),
        }
    }

    async fn confirm_agent_projection_orphan(
        &self,
        agent: &Agent,
    ) -> Result<bool, ResourceAccessStoreError> {
        self.proofs.fetch_add(1, Ordering::SeqCst);
        assert_eq!(agent, &self.original);
        self.proof.clone()
    }

    async fn organization_sandboxes(
        &self,
        _: &SubjectId,
        _: &crate::sandbox::OwnerSandboxQuery,
    ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
        unreachable!()
    }
    async fn shared_sandboxes(
        &self,
        _: &SubjectId,
        _: &[SubjectId],
        _: &crate::sandbox::OwnerSandboxQuery,
    ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
        unreachable!()
    }
    async fn organization_agents(
        &self,
        _: &SubjectId,
        _: &AgentListQuery,
        _: &PageRequest,
    ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
        unreachable!()
    }
}

#[async_trait::async_trait]
impl ResourceShareStore for OrphanStore {
    async fn share_mutation_receipt(
        &self,
        _: &str,
    ) -> Result<Option<ShareMutationReceipt>, ResourceAccessStoreError> {
        unreachable!()
    }
    async fn mutate_share(
        &self,
        _: ShareMutation,
    ) -> Result<ShareMutationReceipt, ResourceAccessStoreError> {
        unreachable!()
    }
    async fn resource_share(
        &self,
        _: &str,
    ) -> Result<Option<ResourceShare>, ResourceAccessStoreError> {
        unreachable!()
    }
}

#[tokio::test]
async fn owner_detail_read_reauthorizes_once_after_repair_and_preserves_store_outage() {
    use crate::RuntimeCapability::Conversation;
    use ResourceAccessStoreError as Store;
    for proof in [Ok(false), Err(Store::Conflict), Err(Store::Unavailable)] {
        let (store, organizations, _, selector) = setup(Reply::Missing).await;
        let agent = history(&store).await;
        let mut orphan = agent.clone();
        orphan.status = AgentStatus::Deleted;
        orphan.deleted_at = Some(NOW.into());
        let access_store = Arc::new(OrphanStore {
            original: orphan,
            healthy: store
                .resource_access_snapshot(&selector.target())
                .await
                .unwrap(),
            first_reads: AtomicUsize::new(0),
            proofs: AtomicUsize::new(0),
            strict_reads: AtomicUsize::new(0),
            proof: proof.clone(),
        });
        assert!(access_store.original.capabilities.supports(Conversation));
        let reads = service(store).with_resource_access(Arc::new(ResourceAccessService::new(
            access_store.clone(),
            organizations,
        )));
        let result = reads
            .transcript_authorized(&context("owner"), None, &agent.id)
            .await;
        assert_eq!(access_store.proofs.load(Ordering::SeqCst), 1);
        if proof == Err(Store::Unavailable) {
            assert_eq!(
                result.unwrap_err(),
                AgentReadError::Access(Store::Unavailable.into())
            );
            assert_eq!(access_store.first_reads.load(Ordering::SeqCst), 1);
            assert_eq!(access_store.strict_reads.load(Ordering::SeqCst), 0);
        } else {
            assert!(result.is_ok());
            assert_eq!(access_store.first_reads.load(Ordering::SeqCst), 2);
            assert_eq!(access_store.strict_reads.load(Ordering::SeqCst), 1);
        }
    }
}

struct DeletingAtRelease;

#[async_trait::async_trait]
impl crate::account_deletion::AccountStanding for DeletingAtRelease {
    async fn erasing(
        &self,
        _: &SubjectId,
    ) -> Result<bool, crate::account_deletion::AccountDeletionError> {
        Ok(false)
    }
    async fn authoritative(
        &self,
        _: &SubjectId,
    ) -> Result<bool, crate::account_deletion::AccountDeletionError> {
        Ok(true)
    }
}

#[tokio::test]
async fn private_missing_sandbox_reason_requires_current_owner_standing() {
    let (store, organizations, _, selector) = setup(Reply::Missing).await;
    let mut orphan = history(&store).await;
    orphan.status = AgentStatus::Deleted;
    orphan.deleted_at = Some(NOW.into());
    let access_store = Arc::new(OrphanStore {
        original: orphan.clone(),
        healthy: store
            .resource_access_snapshot(&selector.target())
            .await
            .unwrap(),
        first_reads: AtomicUsize::new(0),
        proofs: AtomicUsize::new(0),
        strict_reads: AtomicUsize::new(0),
        proof: Ok(true),
    });
    let access = ResourceAccessService::new(access_store.clone(), organizations)
        .with_account_standing(Arc::new(DeletingAtRelease));
    let reads = service(store).with_resource_access(Arc::new(access));
    assert_eq!(
        reads
            .transcript_bounded(&context("owner").caller, &orphan.id)
            .await
            .unwrap_err(),
        AgentReadError::Access(ResourceAccessError::AccountDeletionInProgress),
    );
    assert_eq!(access_store.proofs.load(Ordering::SeqCst), 1);
    assert_eq!(access_store.strict_reads.load(Ordering::SeqCst), 0);
}
