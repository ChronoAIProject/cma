use cma_operation_runner::fenced_timeout::create_workspace_process::*;

#[test]
fn process_open_preserves_model_error_and_credential_order() {
    assert!(matches!(
        workspace_process_open::<u64, u64>(Err(19), true, false, 1, None),
        Err(WorkspaceProcessError::Model(19))
    ));
    assert!(matches!(
        workspace_process_open::<u64, u64>(Ok(()), true, false, 1, Some(7)),
        Err(WorkspaceProcessError::Invalid)
    ));
    assert!(matches!(
        workspace_process_open::<u64, u64>(Ok(()), true, true, 0, None),
        Err(WorkspaceProcessError::Invalid)
    ));
    assert_eq!(
        workspace_process_open::<u64, u64>(Ok(()), true, false, 0, Some(7)).unwrap(),
        7
    );
    assert_eq!(
        workspace_process_open::<u64, u64>(Ok(()), false, false, 1, Some(7)).unwrap(),
        7
    );
}

#[test]
fn process_home_preserves_actual_attachment_and_generation() {
    let plan = workspace_process_home("sandbox", Some(7), Some(19)).unwrap();
    assert_eq!(
        (plan.sandbox, plan.generation, plan.home),
        ("sandbox", 7, 19)
    );
    assert!(workspace_process_home::<u64>("sandbox", Some(7), None).is_none());
    assert!(workspace_process_home("sandbox", None, Some(19)).is_none());
}

#[test]
fn process_request_preserves_selected_home_identity() {
    let plan = workspace_process_request::<u64, u64>(WorkspaceProcessHome {
        sandbox: "sandbox",
        generation: 7,
        home: Ok(19),
    })
    .unwrap();
    assert_eq!(
        (plan.sandbox, plan.generation, plan.home),
        ("sandbox", 7, 19)
    );
    assert!(workspace_process_request::<u64, u64>(WorkspaceProcessHome {
        sandbox: "sandbox",
        generation: 7,
        home: Err(31)
    })
    .is_none());
}

#[test]
fn process_observation_validates_before_boot_match() {
    assert_eq!(
        workspace_process_match::<u64>(Err(31), None, "observed"),
        None
    );
    assert_eq!(
        workspace_process_match::<u64>(Ok(()), None, "observed"),
        Some(true)
    );
    assert_eq!(
        workspace_process_match::<u64>(Ok(()), Some("observed"), "observed"),
        Some(true)
    );
    assert_eq!(
        workspace_process_match::<u64>(Ok(()), Some("original"), "observed"),
        Some(false)
    );
}
