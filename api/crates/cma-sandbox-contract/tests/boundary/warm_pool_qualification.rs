use cma_sandbox_contract::warm_pool_qualification::{
    claim_created, install_claim_created_hook, ClaimCreatedHook, CreatedClaim,
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

struct Recorder {
    expected: CreatedClaim<'static>,
    seen: AtomicUsize,
}

#[async_trait::async_trait]
impl ClaimCreatedHook for Recorder {
    async fn claim_created(&self, claim: CreatedClaim<'_>) {
        assert_eq!(claim, self.expected);
        self.seen.fetch_add(1, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn one_observer_receives_the_exact_created_claim() {
    let claim = CreatedClaim {
        claim_key: "claim-key",
        claim_name: "claim-name",
        claim_uid: "claim-uid",
        sandbox_id: "sandbox",
        pool_id: "pool",
        op_id: "operation",
        op_fence: 29,
    };
    claim_created(claim).await;

    let original = Arc::new(Recorder {
        expected: claim,
        seen: AtomicUsize::new(0),
    });
    let replacement = Arc::new(Recorder {
        expected: claim,
        seen: AtomicUsize::new(0),
    });
    assert!(install_claim_created_hook(original.clone()));
    assert!(!install_claim_created_hook(replacement.clone()));
    assert_eq!(original.seen.load(Ordering::SeqCst), 0);

    claim_created(claim).await;
    assert_eq!(original.seen.load(Ordering::SeqCst), 1);
    assert_eq!(replacement.seen.load(Ordering::SeqCst), 0);
}
