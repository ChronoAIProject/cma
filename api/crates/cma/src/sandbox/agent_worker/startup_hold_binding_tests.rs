use cma_sandbox_ops::agent_worker::startup_holds::StartupHolds;
use layer3_adapter::{
    AdapterError, RuntimeHandle, RuntimeStartupFailure, RuntimeStartupFailureClass,
    RuntimeStartupProbe,
};
use std::time::Duration;
use tokio::time::Instant;

const ADAPTER_DELAY: Duration = Duration::from_secs(15 * 60);

#[tokio::test]
async fn ambiguous_or_mismatched_proof_cannot_seed_a_hold() {
    use crate::sandbox::agent_worker_tests::context_overlap_fixture::parents;
    let (_, mut sandbox, _, _) = parents().await;
    let runtime = sandbox.runtime.as_ref().unwrap().clone();
    let holds = StartupHolds::default();
    let now = Instant::now();
    let startup_error = |generation| {
        Err::<(), _>(AdapterError::RuntimeStartupHold(
            RuntimeStartupFailure::new(RuntimeStartupFailureClass::ExitedBeforeServing, 3)
                .with_probe(RuntimeStartupProbe {
                    runtime: RuntimeHandle::new(&runtime.runtime_id),
                    sandbox_id: sandbox.id.to_string(),
                    generation,
                    next_probe_at: now + ADAPTER_DELAY,
                }),
        ))
    };
    // Legacy runtime data lacks an exact process identity.
    holds.observe(
        &sandbox,
        now,
        &startup_error(runtime.provision_generation.unwrap()),
        now,
    );
    assert!(!holds.pending());
    sandbox.runtime.as_mut().unwrap().boot_id = Some("fixture-process".into());
    holds.observe(
        &sandbox,
        now,
        &startup_error(runtime.provision_generation.unwrap() + 1),
        now,
    );
    assert!(!holds.pending());
    holds.observe(
        &sandbox,
        now,
        &Err::<(), _>(AdapterError::Unavailable("fixture".into())),
        now,
    );
    assert!(!holds.pending());
}
