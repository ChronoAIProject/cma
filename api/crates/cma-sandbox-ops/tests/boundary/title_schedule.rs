use cma_sandbox_ops::title_schedule_rules::*;

#[test]
fn title_schedule_gates() {
    assert!(title_discovery_allowed(false, true, 3, 4));
    assert!(!title_discovery_allowed(false, true, 4, 4));
    assert!(!title_discovery_allowed(false, false, 3, 4));
    assert!(!title_discovery_allowed(true, true, 3, 4));
    assert!(!title_discovery_allowed(false, true, 0, 0));

    assert!(title_start_allowed(3, 4, true));
    assert!(!title_start_allowed(3, 4, false));
    assert!(!title_start_allowed(4, 4, true));

    assert_eq!(title_queue_prefix(0), 0);
    assert_eq!(title_queue_prefix(19), 19);
    assert_eq!(title_queue_prefix(20), 20);
    assert_eq!(title_queue_prefix(21), 20);
    assert_eq!(title_queue_prefix(usize::MAX), 20);
}
