//! Controlled parent writes immediately before the Agent's publication snapshot.
use super::*;

pub(super) fn advance(callback: &Trace, observer: &MongoSandboxStore) {
    let transaction = callback.bodies.fetch_add(1, Ordering::SeqCst) + 1;
    if transaction == 2 {
        let expiry = callback.expire_recovery_publication.lock().unwrap().take();
        if let Some(expiry) = expiry {
            let remaining = expiry
                .duration_since(SystemTime::now())
                .expect("recovery publication starts with a live claim");
            std::thread::sleep(remaining + Duration::from_millis(100));
        }
    }
    let delivery = callback.deliver_initial_credential.lock().unwrap().take();
    if let Some(id) = delivery {
        tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(initial_credential_delivery(observer, &id));
        });
    }
    let ready = callback.publish_ready_workspace.lock().unwrap().take();
    if let Some(mut ready) = ready {
        tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(async {
                let current = observer.get_workspace(&ready.id).await.unwrap().unwrap();
                ready.revision = current.revision + 1;
                ready.next_worktree_number = current.next_worktree_number;
                observer
                    .save_workspace(current.revision, ready)
                    .await
                    .unwrap();
            });
        });
    }
    let advance = {
        let mut pending = callback.workspace_advance.lock().unwrap();
        pending.take_if(|advance| advance.transaction == transaction)
    };
    if let Some(advance) = advance {
        tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(async {
                let mut workspace = observer.get_workspace(&advance.id).await.unwrap().unwrap();
                let revision = workspace.revision;
                workspace.revision += 1;
                workspace.next_worktree_number += 1;
                observer.save_workspace(revision, workspace).await.unwrap();
            });
        });
    }
}

// The callback runs inside the claim's Mongo driver stack. Allocate the
// delivery body here so the nested runtime and this frame hold only a pointer.
fn initial_credential_delivery<'a>(
    observer: &'a MongoSandboxStore,
    id: &'a layer2_core::SandboxId,
) -> futures_util::future::LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let mut sandbox = observer.get_sandbox(id).await.unwrap().unwrap();
        let revision = sandbox.revision;
        assert_eq!(sandbox.status, SandboxStatus::Provisioning);
        assert!(sandbox.runtime.is_some());
        assert!(!sandbox.credential.delivered);
        assert!(sandbox.credential.current.is_none());
        assert!(sandbox.credential.pending.is_some());
        sandbox.credential.current = sandbox.credential.pending.take();
        sandbox.credential.delivered = true;
        sandbox.revision += 1;
        observer.save_sandbox(revision, sandbox).await.unwrap();
    })
}
