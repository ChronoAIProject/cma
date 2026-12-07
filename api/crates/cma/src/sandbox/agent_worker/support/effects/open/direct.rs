use std::sync::Arc;

use layer2_core::sandbox::Sandbox;
use layer3_adapter::RuntimeHandle;

use crate::sandbox::agent_worker::AgentWorker;
use crate::sandbox::runtime_attachment::direct_open_runtime;

struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Resolves a direct-open handle for fresh or takeover `StartAgent` attempts.
///
/// Takeover hydration runs in an isolated spawned task so the caller's ambient
/// `layer3_adapter::owner_protocol` task-local authority is not attached to
/// `hydrate_bound_runtime`'s un-negotiated `RuntimeStatus` boot probe.
pub(super) async fn resolve_direct_open_runtime(
    worker: &AgentWorker,
    sandbox: &Sandbox,
    expected: (u64, &str, &str),
    takeover: bool,
) -> Option<RuntimeHandle> {
    let handle = direct_open_runtime(
        worker.dependencies.adapter.as_ref(),
        &worker.config.deployment_id,
        worker.dependencies.store.as_ref(),
        sandbox,
        expected,
        false,
    )
    .await?;
    if !takeover {
        return Some(handle);
    }
    let adapter = Arc::clone(&worker.dependencies.adapter);
    let deployment = worker.config.deployment_id.clone();
    let store = Arc::clone(&worker.dependencies.store);
    let sandbox = sandbox.clone();
    let (generation, boot_id, home_identity) =
        (expected.0, expected.1.to_owned(), expected.2.to_owned());
    let mut task = AbortOnDrop(tokio::spawn(async move {
        direct_open_runtime(
            adapter.as_ref(),
            &deployment,
            store.as_ref(),
            &sandbox,
            (generation, boot_id.as_str(), home_identity.as_str()),
            true,
        )
        .await
    }));
    (&mut task.0).await.ok().flatten()
}
