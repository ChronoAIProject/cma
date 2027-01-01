use cma_sandbox_adapter::hosted_retained_json_policy::*;

#[test]
fn original_limits_and_overflow() {
    assert!(retained_json_payload_allowed(4 * 1024 * 1024));
    assert!(!retained_json_payload_allowed(4 * 1024 * 1024 + 1));
    assert_eq!(retained_json_scratch(11), Some(1057));
    assert_eq!(retained_json_string(11), Some(1046));
    assert_eq!(retained_json_tree(11, 3), Some(4118));
    assert_eq!(retained_json_nodes(3), Some(3072));
    assert_eq!(retained_json_nodes(usize::MAX), None);
    assert_eq!(retained_json_scratch(usize::MAX), None);
    assert_eq!(retained_json_string(usize::MAX), None);
    assert_eq!(retained_json_tree(usize::MAX, 0), None);
    assert_eq!(retained_json_tree(0, usize::MAX), None);
    let last = (usize::MAX - 1024) / 3;
    assert_eq!(retained_json_scratch(last), Some(3 * last + 1024));
    assert_eq!(retained_json_scratch(last + 1), None);
    let last = (usize::MAX - 1024) / 2;
    assert_eq!(retained_json_string(last), Some(2 * last + 1024));
    assert_eq!(retained_json_string(last + 1), None);
    assert_eq!(retained_json_tree(last, 0), Some(2 * last + 1024));
    assert_eq!(retained_json_tree(last, 1), None);
}

#[test]
fn only_owned_json_shares() {
    assert!(retained_json_shareable(false));
    assert!(!retained_json_shareable(true));
}

#[test]
fn actual_root_or_result_projection() {
    use cma_sandbox_adapter::hosted_retained_json::JsonFrame;
    use serde_json::{json, Value};
    use std::sync::Arc;
    type Frame = JsonFrame<(), Arc<Value>, (), (), ()>;
    let root = json!({"result":{"value":3},"sibling":"kept"});
    for frame in [Frame::legacy(root.clone()), Frame::accounted(root.clone(),|| ()), Frame::admitted(Arc::new(root.clone()))] {
        assert_eq!(*frame,root);
        let view=frame.into_result();
        assert_eq!(*view,json!({"value":3}));
    }
    let missing = Frame::accounted(json!({"other":true}),|| ());
    assert_eq!(*missing.into_result(),Value::Null);
}

#[test]
fn preparation_keeps_the_original_reserved_owner() {
    assert_eq!(retained_json_preparation(Some(7u64)), JsonPreparation::Admitted(7));
    assert_eq!(retained_json_preparation(None::<u64>), JsonPreparation::Legacy);
}
