use super::*;
use crate::sandbox::{
    RetainedRecoveryDisposition, RetainedRecoveryInspector, RetainedRecoveryService,
    RetainedRecoverySnapshot,
};
use futures_util::FutureExt;
use tokio::sync::Semaphore;

struct Evidence {
    entered: AtomicUsize,
    release: Semaphore,
}

impl Evidence {
    async fn observe(&self) {
        self.entered.fetch_add(1, Ordering::SeqCst);
        self.release.acquire().await.unwrap().forget();
    }
}

#[async_trait]
impl RetainedRecoveryInspector for Evidence {
    async fn inspect(&self, _: &RetainedRecoverySnapshot) -> RetainedRecoveryDisposition {
        self.observe().await;
        RetainedRecoveryDisposition::ExactBootReplacement
    }
}

#[async_trait]
impl RetainedReopenVerifier for Evidence {
    async fn verify(
        &self,
        snapshot: &RetainedReopenSnapshot,
    ) -> Result<RetainedReopenProof, SandboxStoreError> {
        self.observe().await;
        let mut proof = proof(snapshot);
        proof.histories[0].agent_id = snapshot.retained.agents[0].id.to_string();
        Ok(proof)
    }
}

fn seed(store: &InMemorySandboxStore, n: usize) -> (crate::Caller, SandboxId) {
    let mut snapshot = crate::sandbox::retained_reopen_tests::fixture().snapshot;
    let parent = &mut snapshot.retained.sandbox;
    parent.id = SandboxId(format!("sbx_{n}"));
    parent.owner = crate::SubjectId(format!("owner-{n}"));
    parent.lifecycle.home = Some(Box::new(crate::sandbox::runtime_update_test_support::home(
        &parent.id,
    )));
    let agent = &mut snapshot.retained.agents[0];
    let workspace = &mut snapshot.retained.workspaces[0];
    let tree = &mut snapshot.worktrees[0];
    workspace.id = crate::WorkspaceId(format!("wsp_{n}"));
    workspace.sandbox_id = parent.id.clone();
    workspace.owner = parent.owner.clone();
    agent.id = crate::AgentId(format!("agt_{n}"));
    agent.owner = parent.owner.clone();
    agent.sandbox_id = parent.id.clone();
    agent.workspace_id = workspace.id.clone();
    agent.worktree_id = crate::WorktreeId(format!("wkt_{n}"));
    tree.id = agent.worktree_id.clone();
    tree.owner = parent.owner.clone();
    tree.sandbox_id = parent.id.clone();
    tree.workspace_id = workspace.id.clone();
    tree.agent_id = Some(agent.id.clone());
    insert(store, snapshot)
}

async fn exercise(reopen: bool) {
    let store = Arc::new(InMemorySandboxStore::default());
    let owners: Vec<_> = (0..101).map(|n| seed(&store, n)).collect();
    let evidence = Arc::new(Evidence {
        entered: AtomicUsize::new(0),
        release: Semaphore::new(0),
    });
    let reads = RetainedRecoveryService::new(store.clone(), evidence.clone());
    let writes = RetainedReopenService::new(store.clone(), evidence.clone(), true);
    let request = |n: usize| {
        let (caller, id) = &owners[n];
        let (reads, writes) = (&reads, &writes);
        Box::pin(async move {
            if reopen {
                writes
                    .request(caller, id, 7, "reopen", true)
                    .await
                    .map(|_| ())
                    .map_err(|e| matches!(e, E::Unavailable))
            } else {
                let result = reads
                    .assess(caller, id)
                    .await
                    .map_err(|e| matches!(e, crate::sandbox::RetainedRecoveryError::Unavailable))?;
                assert_eq!(
                    result.disposition,
                    RetainedRecoveryDisposition::ExactBootReplacement
                );
                Ok(())
            }
        })
    };
    let mut pending = Vec::new();
    for n in 0..100 {
        let mut first = request(n);
        assert!(
            first.as_mut().now_or_never().is_none(),
            "first request for owner {n} refused"
        );
        pending.push(first);
    }
    assert_eq!(evidence.entered.load(Ordering::SeqCst), 2);
    assert_eq!(request(100).now_or_never(), Some(Err(true)));
    assert_eq!(request(0).now_or_never(), Some(Err(true)));
    drop(pending.pop().unwrap());
    let mut replacement = request(99);
    assert!(replacement.as_mut().now_or_never().is_none());
    pending.push(replacement);
    evidence.release.add_permits(100);
    for outcome in futures_util::future::join_all(pending).await {
        outcome.unwrap();
    }
    assert_eq!(evidence.entered.load(Ordering::SeqCst), 100);
    let state = store.lock();
    for (_, id) in &owners[..100] {
        assert_eq!(state.retained_reopen_receipts.contains_key(id), reopen);
        assert_eq!(
            state.sandbox_events.get(id).map_or(0, Vec::len),
            usize::from(reopen)
        );
    }
}

#[tokio::test]
async fn one_hundred_distinct_owners_can_assess_retained_homes() {
    exercise(false).await;
}

#[tokio::test]
async fn one_hundred_distinct_owners_can_reopen_retained_homes() {
    exercise(true).await;
}

#[tokio::test(start_paused = true)]
async fn public_assessment_and_reopen_share_workers_and_queue_deadlines() {
    let store = Arc::new(InMemorySandboxStore::default());
    let owners: Vec<_> = (0..4).map(|n| seed(&store, n)).collect();
    let evidence = Arc::new(Evidence {
        entered: AtomicUsize::new(0),
        release: Semaphore::new(0),
    });
    let reads = RetainedRecoveryService::new(store.clone(), evidence.clone());
    let writes = RetainedReopenService::new(store.clone(), evidence.clone(), true);
    let read = |n: usize| reads.assess_with_reopening(&owners[n].0, &owners[n].1, Some(&writes));
    let write = |n: usize| writes.request(&owners[n].0, &owners[n].1, 7, "reopen", true);
    let mut active_read = Box::pin(read(0));
    let mut active_write = Box::pin(write(1));
    assert!(active_read.as_mut().now_or_never().is_none());
    assert!(active_write.as_mut().now_or_never().is_none());
    let mut waiting_read = Box::pin(read(2));
    let mut waiting_write = Box::pin(write(3));
    assert!(waiting_read.as_mut().now_or_never().is_none());
    assert!(waiting_write.as_mut().now_or_never().is_none());
    assert_eq!(evidence.entered.load(Ordering::SeqCst), 2);
    tokio::time::advance(std::time::Duration::from_secs(26)).await;
    // Make a slot ready at the same poll as the expired timer.
    drop(active_read);
    assert!(matches!(
        waiting_read.await,
        Err(crate::sandbox::RetainedRecoveryError::Unavailable)
    ));
    assert!(matches!(waiting_write.await, Err(E::Unavailable)));
    assert_eq!(evidence.entered.load(Ordering::SeqCst), 2);
    drop(active_write);
    assert!(store.lock().retained_reopen_receipts.is_empty());
    evidence.release.add_permits(2);
    let (assessment, accepted) = tokio::join!(read(2), write(3));
    let assessment = assessment.unwrap();
    assert_eq!(
        assessment.disposition,
        RetainedRecoveryDisposition::ExactBootReplacement
    );
    // The memory store supplies inspection evidence only for a GET.
    assert!(!assessment.admission_enabled);
    assert_eq!(accepted.unwrap().revision, 8);
    assert_eq!(store.lock().retained_reopen_receipts.len(), 1);
}
