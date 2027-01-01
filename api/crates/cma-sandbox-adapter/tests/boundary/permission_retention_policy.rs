use cma_sandbox_adapter::hosted_permission_retention_policy::*;

#[test]
fn original_scope_selection_and_capacity() {
    assert_eq!(permission_intent_code(PermissionIntent::Allow),1);
    assert_eq!(permission_intent_code(PermissionIntent::Deny),2);
    assert_eq!(permission_intent_code(PermissionIntent::Abort),3);
    assert!(!permission_is_selected(0));
    assert!(permission_is_selected(1));
    assert!(permission_is_selected(3));
    assert!(permission_finish_allowed(false,None));
    assert!(!permission_finish_allowed(true,Some(false)));
    assert!(permission_finish_allowed(true,Some(true)));
    assert!(permission_table_available(127,128));
    assert!(!permission_table_available(128,128));
}

#[test]
fn permission_reply_prefers_once_then_first_matching_option() {
    use PermissionChoice::*;
    let rows=[AllowAlways,RejectAlways,AllowOnce,RejectOnce,AllowOnce,RejectOnce];
    assert_eq!(permission_choice_index(0,&rows),None);
    assert_eq!(permission_choice_index(1,&rows),Some(2));
    assert_eq!(permission_choice_index(2,&rows),Some(3));
    assert_eq!(permission_choice_index(3,&rows),None);
    assert_eq!(permission_choice_index(255,&rows),None);
    assert_eq!(permission_choice_index(1,&[AllowAlways,AllowAlways]),Some(0));
    assert_eq!(permission_choice_index(2,&[RejectAlways,RejectAlways]),Some(0));
    assert_eq!(permission_choice_index(1,&[Other,RejectOnce]),None);
}

#[test]
fn permission_option_bounds_check_every_observed_row() {
    assert!(permission_option_lengths_allowed(0,&[]));
    assert!(permission_option_lengths_allowed(64,&[256;64]));
    assert!(!permission_option_lengths_allowed(65,&[0;64]));
    assert!(!permission_option_lengths_allowed(2,&[1,257]));
    assert!(!permission_option_lengths_allowed(2,&[1]));
}

#[test]
fn keeps_exact_call_shape_and_scope() {
    use PermissionCallShape::*;
    assert_eq!(permission_call_bytes(Text(0)), Some(0));
    assert_eq!(permission_call_bytes(Text(256)), Some(256));
    assert_eq!(permission_call_bytes(Text(257)), None);
    assert_eq!(permission_call_bytes(Number), Some(256));
    assert_eq!(permission_call_bytes(Other), None);
    assert!(permission_scope_matches(&[3, 7], &[3, 7]));
    assert!(!permission_scope_matches(&[3, 7], &[3, 9]));
    assert!(!permission_scope_matches(&[3, 7], &[3]));
}
