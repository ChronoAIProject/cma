use cma_sandbox_ops::agent_worker::{
    open_concurrency::OpenConcurrencyGate,
    open_concurrency_rules::{open_capacity_budget, open_positive_count},
};
use layer2_core::SandboxId;
use layer3_adapter::agent_sandbox::RuntimeCapacityConfig;

#[test]
fn open_capacity_rules_keep_each_reserve_and_zero_floor() {
    assert_eq!(open_capacity_budget(16, 4, 22, 5), (12, 17));
    assert_eq!(open_capacity_budget(4, 4, 3, 8), (0, 0));
    assert_eq!(open_capacity_budget(9, 1, 2, 4), (8, 0));
    assert!(!open_positive_count(0));
    assert!(open_positive_count(1));
}

#[tokio::test]
async fn sandbox_wait_does_not_consume_shared_open_capacity() {
    let gate = OpenConcurrencyGate::new(RuntimeCapacityConfig::default());
    let first = SandboxId("first".into());
    let second = SandboxId("second".into());
    let first_one = gate.acquire(&first).await;
    let first_two = gate.acquire(&first).await;
    let mut third_in_first = std::pin::pin!(gate.acquire(&first));
    assert!(futures_util::poll!(third_in_first.as_mut()).is_pending());

    // Both unused shared permits still reach another Sandbox.
    let second_one = futures_util::poll!(std::pin::pin!(gate.acquire(&second)));
    let second_two = futures_util::poll!(std::pin::pin!(gate.acquire(&second)));
    assert!(second_one.is_ready() && second_two.is_ready());
    drop(first_one);
    let third_in_first = third_in_first.await;
    drop((first_two, third_in_first, second_one, second_two));
}
