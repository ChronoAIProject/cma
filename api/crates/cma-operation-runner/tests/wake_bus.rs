use cma_kit_redis::WakeEvent;
use cma_operation_runner::wake_bus::local_wake;

#[test]
fn wake_follows_live_scope_and_refuses_draining_members() {
    let event = WakeEvent::Discovery(7);
    assert!(local_wake(event, true, &[3, 7, 8]));
    assert!(!local_wake(event, true, &[3, 8]));
    assert!(!local_wake(event, false, &[7]));
    assert!(local_wake(WakeEvent::Subscribed, true, &[7]));
    assert!(!local_wake(WakeEvent::Subscribed, false, &[7]));
    assert!(!local_wake(WakeEvent::Subscribed, true, &[]));
}
