pub(crate) use cma_auth::dependency_test_support::*;

pub(crate) mod worker_stack;

/// Drive a test whose fixture work exceeds the default test thread stack even
/// with its future boxed on the heap. The boxed test future is polled on a
/// named, joined test-owned thread with a 16 MiB stack, so the test does not
/// depend on `RUST_MIN_STACK`, and an overflow names this thread. A separate
/// test exercises the production worker path with a 2 MiB stack.
pub(crate) fn on_test_stack<F>(test: impl FnOnce() -> F + Send + 'static)
where
    F: std::future::Future<Output = ()>,
{
    std::thread::Builder::new()
        .name("cma-test-fixture-16mib".into())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(Box::pin(async move { test().await }));
        })
        .unwrap()
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
}

#[path = "../../cmaeg/tests/support/child_listener.rs"]
pub(crate) mod child_listener;
pub(crate) mod gateway_process;

pub(crate) mod owner_epoch_contract;
