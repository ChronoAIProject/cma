pub(crate) use cma_am_auth::dependency_test_support::*;

/// Drive a test whose native fixture and Mongo futures are larger than the
/// default test thread stack on a thread that names its own stack, so the
/// test does not depend on `RUST_MIN_STACK`.
pub(crate) fn on_test_stack<F>(test: impl FnOnce() -> F + Send + 'static)
where
    F: std::future::Future<Output = ()>,
{
    std::thread::Builder::new()
        .stack_size(32 * 1024 * 1024)
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(test());
        })
        .unwrap()
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
}
