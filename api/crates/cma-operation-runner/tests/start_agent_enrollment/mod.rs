use cma_operation_runner::fenced_timeout::start_agent_enrollment::*;

#[test]
fn tool_scope_checks_creation_before_credential() {
    use StartupToolScopeStep::*;
    let created: Result<u8, u16> = Ok(11);
    let failed: Result<u8, u16> = Err(7);
    assert!(matches!(
        startup_tool_scope_step(None::<u8>, Some(&created), Some(true)),
        Refuse
    ));
    assert!(matches!(
        startup_tool_scope_step(Some(5u8), None::<&Result<u8, u16>>, Some(true)),
        ReadCreation(5)
    ));
    assert!(matches!(
        startup_tool_scope_step(Some(5u8), Some(&failed), Some(true)),
        Refuse
    ));
    assert!(matches!(
        startup_tool_scope_step(Some(5u8), Some(&created), None),
        CheckLineage(5, 11)
    ));
    assert!(matches!(
        startup_tool_scope_step(Some(5u8), Some(&created), Some(false)),
        Refuse
    ));
    assert!(matches!(
        startup_tool_scope_step(Some(5u8), Some(&created), Some(true)),
        ReadCredential(5, 11)
    ));
}

#[test]
fn tool_clock_preserves_elapsed_seconds() {
    assert_eq!(startup_tool_clock(Ok::<u64, u8>(0)), Some(0));
    assert_eq!(startup_tool_clock(Ok::<u64, u8>(u64::MAX)), Some(u64::MAX));
    assert_eq!(startup_tool_clock(Err::<u64, u8>(7)), None);
}

#[test]
fn retained_tool_checks_request_before_the_actual_agent_fence() {
    use StartupRetainedToolStep::*;
    assert!(matches!(
        startup_retained_tool_step(None, Some(5u8), Some(true)),
        ReadIdentity
    ));
    assert!(matches!(
        startup_retained_tool_step(Some(false), Some(5u8), Some(true)),
        Refuse
    ));
    assert!(matches!(
        startup_retained_tool_step(Some(true), None::<u8>, Some(true)),
        Refuse
    ));
    assert!(matches!(
        startup_retained_tool_step(Some(true), Some(5u8), None),
        CheckFence(5)
    ));
    assert!(matches!(
        startup_retained_tool_step(Some(true), Some(5u8), Some(false)),
        Refuse
    ));
    assert!(matches!(
        startup_retained_tool_step(Some(true), Some(5u8), Some(true)),
        Accept
    ));
}
