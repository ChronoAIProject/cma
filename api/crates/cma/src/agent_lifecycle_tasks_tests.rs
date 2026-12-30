use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Dropped(Arc<AtomicUsize>);
impl Drop for Dropped {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn shutdown_registration_closes_discovery_and_joins_its_captured_workers() {
    let scope = LifecycleDrain::new(2);
    let dropped = Arc::new(AtomicUsize::new(0));
    let worker = Dropped(dropped.clone());
    assert!(scope.spawn(async move {
        let _worker = worker;
        std::future::pending::<()>().await;
    }));
    let mut shutdown = crate::shutdown::ShutdownCoordinator::new();
    shutdown.register_lifecycle(scope.clone());
    shutdown.signal();
    assert!(scope.is_closed());
    assert!(!scope.spawn(async { panic!("late discovery started work") }));
    shutdown
        .drain_lifecycles(Duration::from_secs(1))
        .await
        .unwrap();
    assert_eq!(dropped.load(Ordering::SeqCst), 1);
    assert_eq!(shutdown.drain().await, 0);
}
