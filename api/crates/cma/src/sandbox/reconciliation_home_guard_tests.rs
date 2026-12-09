use super::*;

pub(super) static LEASE: OrphanLease = OrphanLease {
    member_instance_id: String::new(),
    placement_revision: 0,
    fence: 0,
};

pub(super) struct Confirmed;

#[async_trait::async_trait]
impl OrphanLeaseCheck for Confirmed {
    async fn is_current(&self, _: &OrphanLease) -> Result<bool, SandboxStoreError> {
        Ok(true)
    }
}

#[tokio::test(start_paused = true)]
async fn completed_inventory_expires_from_the_first_page() {
    let started = Instant::now();
    tokio::time::advance(RUNTIME_PROOF_AGE - Duration::from_secs(1)).await;
    let proof = RuntimeProof::new(Vec::new(), started);
    assert!(proof.is_current_for("fixture"));
    tokio::time::advance(Duration::from_secs(1)).await;
    assert!(!proof.is_current_for("fixture"));
}
