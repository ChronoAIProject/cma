use cma_conversation_service::operation_authority::rules::{
    issued_interrupt_scope, operation_agent_identity, operation_agent_stop, operation_authority,
    operation_caller, OperationAuthority, OperationCaller,
};

#[test]
fn authorized_read_requires_the_exact_agent_and_retains_the_stop_status() {
    use cma_sandbox_domain::status::AgentStatus::{Ready, Working};

    assert!(operation_agent_identity("agent", "agent"));
    assert!(!operation_agent_identity("agent", "other"));
    assert!(!operation_agent_identity("agent", "agent "));
    assert_eq!(operation_agent_stop(Ready, None::<&u64>), Ok(()));
    assert_eq!(operation_agent_stop(Working, Some(&"owner stop")), Err(Working));
}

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

#[test]
fn owned_agent_refusals_preserve_visibility_order() {
    use cma_conversation_service::operation_authority::rules::{
        authorized_operation_read, AgentReadAccess, AgentReadRefusal,
    };
    use cma_sandbox_domain::status::AgentStatus::{Ready, Working};

    let scoped = AgentReadAccess::Scoped;
    let allowed = AgentReadAccess::Personal { interact: true };
    let denied = AgentReadAccess::Personal { interact: false };
    let stopped = Some(&"owner stop");
    assert_eq!(
        authorized_operation_read("agent", "other", scoped, Working, stopped),
        Err(AgentReadRefusal::NotFound)
    );
    assert_eq!(
        authorized_operation_read("agent", "agent", denied, Working, stopped),
        Err(AgentReadRefusal::NotFound)
    );
    assert_eq!(
        authorized_operation_read("agent", "agent", scoped, Working, stopped),
        Err(AgentReadRefusal::Stopped(Working))
    );
    assert_eq!(
        authorized_operation_read("agent", "agent", allowed, Ready, None::<&&str>),
        Ok(())
    );
}
