use cma_sandbox_domain::bootstrap_inputs::*;

#[test]
fn bootstrap_inputs_obey_original_bounds_and_release() {
    assert!(provisioning_execution_valid(1, 1, 1));
    assert!(provisioning_execution_valid(600, 1_800, 1_000));
    for (command, total, depth) in [
        (0, 1, 1),
        (601, 1800, 1),
        (600, 599, 1),
        (600, 1801, 1),
        (1, 1, 0),
        (1, 1, 1001),
    ] {
        assert!(!provisioning_execution_valid(command, total, depth));
    }
    assert_eq!(home_attachment_receipt(true, Some(&"receipt")), None);
    assert_eq!(
        home_attachment_receipt(false, Some(&"receipt")),
        Some(&"receipt")
    );
    assert_eq!(home_attachment_receipt::<&str>(false, None), None);
}
