use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::error::RuntimeStartupFailureClass;
use cma_sandbox_contract::runtime_startup::{RuntimeStartupFailure, RuntimeStartupProbe};
use std::time::Duration;
use tokio::time::Instant;

#[test]
fn runtime_startup_failure_keeps_its_class_count_and_exact_probe() {
    let now = Instant::now();
    let first = RuntimeStartupProbe {
        runtime: RuntimeHandle::new("fixture-runtime"),
        sandbox_id: "fixture-sandbox".to_owned(),
        generation: 4,
        next_probe_at: now,
    };
    let replacement = RuntimeStartupProbe {
        runtime: RuntimeHandle::new("replacement-runtime"),
        sandbox_id: "fixture-sandbox".to_owned(),
        generation: 5,
        next_probe_at: now + Duration::from_secs(2),
    };

    assert_eq!(RuntimeStartupFailure::START_LIMIT, 3);
    let failure = RuntimeStartupFailure::new(RuntimeStartupFailureClass::Terminated, 7);
    assert_eq!(failure.class, RuntimeStartupFailureClass::Terminated);
    assert_eq!(failure.consecutive, 7);
    assert_eq!(failure.probe(), None);
    assert_eq!(failure.to_string(), "terminated; consecutive=7");

    let failure = failure.with_probe(first.clone());
    assert_eq!(failure.probe(), Some(&first));
    let failure = failure.with_probe(replacement.clone());
    assert_eq!(failure.probe(), Some(&replacement));
    assert_eq!(failure.to_string(), "terminated; consecutive=7");
    assert_eq!(format!("{replacement:?}"), "RuntimeStartupProbe { .. }");
}
