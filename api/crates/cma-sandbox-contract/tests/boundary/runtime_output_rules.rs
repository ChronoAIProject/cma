use cma_sandbox_contract::runtime_output_rules::{ack_identity_fits, ack_copy_bytes};

#[test]
fn ack_identity_fits_handles_exact_bounds() {
    assert!(ack_identity_fits(36, 1024, 64));
    assert!(!ack_identity_fits(37, 1024, 64));
    assert!(!ack_identity_fits(36, 1025, 64));
    assert!(!ack_identity_fits(36, 1024, 65));
}

#[test]
fn ack_copy_bytes_handles_exact_bounds() {
    assert_eq!(ack_copy_bytes(8, 7), Some(63));
    assert_eq!(ack_copy_bytes(usize::MAX, 0), None);
    assert_eq!(ack_copy_bytes(1, usize::MAX), None);
}
