use cma_conversation_service::operation_authority::rules::{
    issued_interrupt_scope, operation_authority, operation_caller, OperationAuthority, OperationCaller,
};

#[test]
fn issued_interrupt_requires_original_agent_and_turn() {
    assert!(issued_interrupt_scope("a", "a", false, Some(3), Some(3)));
    assert!(!issued_interrupt_scope("a", "b", false, Some(3), Some(3)));
    assert!(!issued_interrupt_scope("a", "a", true, Some(3), Some(3)));
    assert!(!issued_interrupt_scope("a", "a", false, None, None));
    assert!(!issued_interrupt_scope("a", "a", false, Some(3), Some(4)));
}

#[test]
fn operation_authority_preserves_caller_and_scope() {
    let scoped = OperationCaller {
        subject: "origin",
        grants: &[1, 3],
    };
    assert!(operation_caller(scoped, scoped));
    assert!(!operation_caller(
        scoped,
        OperationCaller {
            subject: "other",
            ..scoped
        }
    ));
    assert!(!operation_caller(
        scoped,
        OperationCaller {
            grants: &[1],
            ..scoped
        }
    ));
    assert!(!operation_caller(
        scoped,
        OperationCaller {
            grants: &[1, 4],
            ..scoped
        }
    ));
    assert!(!operation_caller(
        scoped,
        OperationCaller {
            grants: &[3, 1],
            ..scoped
        }
    ));
    assert!(operation_authority(Some(7u8), Some(9u16)) == OperationAuthority::Settings(7u8));
    assert!(operation_authority(None::<u8>, Some(9u16)) == OperationAuthority::Command(9u16));
    assert!(operation_authority(None::<u8>, None::<u16>) == OperationAuthority::Personal);
}
