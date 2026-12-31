use cma_sandbox_domain::agent_operation::admission::{
    admit_operation_approval, valid_operation_approval_id,
};
use cma_sandbox_domain::SandboxModelError;

#[test]
fn operation_intent_preserves_approval_identifier_and_decision() {
    let maximum = "é".repeat(256);
    for id in ["  request β  ".to_owned(), maximum.clone()] {
        assert!(valid_operation_approval_id(&id));
        assert_eq!(admit_operation_approval(id.clone(), 2), Ok((id, 2)));
    }
    let refusal = SandboxModelError::invalid_value("agent.operation.intent");
    for id in [
        String::new(),
        "\u{2000}".to_owned(),
        "request\u{1f}x".to_owned(),
        "request\u{7f}x".to_owned(),
        "request\u{9f}x".to_owned(),
        maximum + "a",
    ] {
        assert!(!valid_operation_approval_id(&id));
        assert_eq!(admit_operation_approval(id, 2), Err(refusal.clone()));
    }
    for codepoint in 0..=char::MAX as u32 {
        let Some(scalar) = char::from_u32(codepoint) else {
            continue;
        };
        let mut buffer = [0; 4];
        let id = scalar.encode_utf8(&mut buffer);
        assert_eq!(valid_operation_approval_id(id), !scalar.is_control() && !scalar.is_whitespace());
    }
}
