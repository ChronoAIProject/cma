use cma_operation_runner::fenced_timeout::{
    create_workspace_provenance::*, create_workspace_runtime::WorkspaceMutationTarget,
};

#[test]
fn exact_receiver_provenance_retains_home_error_and_origin() {
    let target = |home| WorkspaceMutationTarget::Target {
        sandbox: "sandbox",
        generation: 7,
        boot: "boot",
        home,
        originating_fence: 3,
    };
    assert!(matches!(
        workspace_provenance::<u64, u64>(WorkspaceMutationTarget::Conflict),
        Err(WorkspaceProvenanceError::Conflict)
    ));
    assert!(matches!(
        workspace_provenance::<u64, u64>(WorkspaceMutationTarget::NotReady),
        Err(WorkspaceProvenanceError::NotReady)
    ));
    assert!(matches!(
        workspace_provenance::<u64, u64>(target(None)),
        Err(WorkspaceProvenanceError::NotReady)
    ));
    assert!(matches!(
        workspace_provenance(target(Some(Err(19)))),
        Err(WorkspaceProvenanceError::Corrupt(19))
    ));
    let selected = workspace_provenance(target(Some(Ok(21)))).unwrap();
    assert_eq!(selected.sandbox, "sandbox");
    assert_eq!(selected.generation, 7);
    assert_eq!(selected.boot, "boot");
    assert_eq!(selected.home_identity, 21);
    assert_eq!(selected.originating_fence, 3);
    assert!(selected.workspace_id.is_none());
}
