use cma_sandbox_adapter::hosted_acp_identity_policy::*;

#[test]
fn original_pending_and_correlation_bounds() {
    assert!(pending_registration_allowed(false,128,Some(true)));
    assert!(pending_registration_allowed(true,127,Some(false)));
    assert!(!pending_registration_allowed(true,128,None));
    assert!(!pending_registration_allowed(true,4,Some(true)));
    assert_eq!(descriptor_layout_expansion(25), Some(100));
    assert_eq!(descriptor_layout_expansion(usize::MAX), None);
    assert_eq!(handshake_descriptor_add(5,7), Some(12));
    assert_eq!(handshake_descriptor_add(usize::MAX,1), None);
    assert_eq!(rpc_correlation_bytes(10),Some(77));
    assert_eq!(rpc_correlation_bytes(100),Some(132));
    assert_eq!(rpc_correlation_bytes(usize::MAX),None);
}
