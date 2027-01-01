use cma_sandbox_adapter::hosted_provider_attachment_scan::*;

#[test]
fn late_order_refusal_and_first_exact_receipt() {
    assert!(attachment_orders_allow_issue(&[]));
    assert!(attachment_orders_allow_issue(&[None, Some(true)]));
    assert!(!attachment_orders_allow_issue(&[None, Some(true), Some(false)]));
    let rows = [
        Some(("boot", "other")),
        Some(("old", "operation")),
        None,
        Some(("boot", "operation")),
        Some(("boot", "operation")),
    ];
    assert_eq!(first_attachment_receipt(&rows, "boot", "operation"), Some(3));
    assert_eq!(first_attachment_receipt(&rows[..3], "boot", "operation"), None);
}

#[test]
fn boot_id_checks_all_bytes() {
    assert!(attachment_boot_id_allowed(b"0123456789abcdef0123456789abcdef"));
    assert!(!attachment_boot_id_allowed(b"0123456789abcdef0123456789abcdeF"));
    assert!(!attachment_boot_id_allowed(b"0123456789abcdef0123456789abcdeg"));
    assert!(!attachment_boot_id_allowed(b"0123456789abcdef"));
}
