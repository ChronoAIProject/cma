use cma_sandbox_adapter::hosted_acp_ingress_components::{
    conversation_pool_storage_bytes, covers_conversation_pool_storage,
};

#[test]
fn conversation_pool_total_keeps_the_exact_plan_bound() {
    assert_eq!(conversation_pool_storage_bytes(0), Some(0));
    assert_eq!(conversation_pool_storage_bytes(73), Some(438));
    assert_eq!(
        conversation_pool_storage_bytes(715_827_882),
        Some(4_294_967_292)
    );
    assert_eq!(conversation_pool_storage_bytes(715_827_883), None);
    assert_eq!(conversation_pool_storage_bytes(usize::MAX), None);
}

#[test]
fn conversation_pool_allowance_includes_exact_equality() {
    assert!(!covers_conversation_pool_storage(63, 64));
    assert!(covers_conversation_pool_storage(64, 64));
    assert!(covers_conversation_pool_storage(65, 64));
    assert!(covers_conversation_pool_storage(0, 0));
}
