use cma_sandbox_adapter::{hosted_acp_ingress as ingress, hosted_acp_ingress_policy::*};
use serde_json::json;

#[test]
fn original_admitted_ingress_boundaries() {
    assert_eq!(ingress_update_route(true,Some("session/request_permission"),true),UpdateRoute::Permission);
    assert_eq!(ingress_update_route(true,Some("session/update"),false),UpdateRoute::Session);
    assert_eq!(ingress_update_route(true,Some("session/update"),true),UpdateRoute::Skip);
    assert_eq!(ingress_update_route(false,Some("session/request_permission"),false),UpdateRoute::Skip);
    assert!(ingress_terminal_allowed(true,false,true));
    assert!(!ingress_terminal_allowed(true,true,true));
    assert!(!ingress_terminal_allowed(true,false,false));
    assert!(ingress_control_size_allowed(true,4096));
    assert!(!ingress_control_size_allowed(true,4097));
    assert!(ingress_control_size_allowed(false,4097));
    assert_eq!(ingress_wire_size(50,50,100),Some(100));
    assert_eq!(ingress_wire_size(50,51,100),None);
    assert_eq!(ingress_wire_size(usize::MAX,1,usize::MAX),None);
    assert_eq!(terminal_diagnostic_size(12),Some(1060));
    assert_eq!(terminal_diagnostic_size(usize::MAX),None);
    assert!(positive_attachment_count(1));
    assert!(!positive_attachment_count(0));
    assert_eq!(control_write_route(None), ControlWriteRoute::Legacy);
    assert_eq!(control_write_route(Some(true)), ControlWriteRoute::Retired);
    assert_eq!(control_write_route(Some(false)), ControlWriteRoute::Admitted);
    assert_eq!(control_reply_result(false, Err(7u8)), Ok(()));
    assert_eq!(control_reply_result(true, Err(7u8)), Err(7u8));
    let quoted = json!({"text": "a\"\né"});
    assert_eq!(ingress::wire_length(&quoted).unwrap(),serde_json::to_vec(&quoted).unwrap().len());
    let maximum = json!("a".repeat(4194302));
    let excess = json!("a".repeat(4194303));
    assert_eq!(ingress::wire_length(&maximum).unwrap(),4194304);
    assert!(ingress::wire_length(&excess).is_err());
    assert!(ingress::valid_prompt_id(&format!("cma-prompt-v1-{}","Aa09".repeat(16))));
    assert!(!ingress::valid_prompt_id(&format!("cma-prompt-v1-{}","G".repeat(64))));
    assert!(!ingress::valid_prompt_id(&format!("x{}","a".repeat(64))));
    assert!(!ingress::valid_prompt_id(&format!("cma-prompt-v1-{}","a".repeat(63))));
}
