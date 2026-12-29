use cma_operation_runner::removal::removal_receipt_matches;
use cma_runtime_wire::fenced::{FencedReceipt, FencedRequest};
use cma_runtime_wire::wire::v4::{RemoveWorkspacePayload, RemoveWorkspaceReceipt};

#[test]
fn requires_the_exact_removal_receipt_identity() {
    let request = FencedRequest::<_, (), ()>::new(
        19,
        RemoveWorkspacePayload::<()> {
            rt_op_id: "fixture-operation".into(),
            workspace_id: "fixture-workspace".into(),
            name: "checkout".into(),
            agent_slots: Vec::new(),
        },
    );
    for (fence, operation, workspace, matches) in [
        (19, "fixture-operation", "fixture-workspace", true),
        (18, "fixture-operation", "fixture-workspace", false),
        (19, "another-operation", "fixture-workspace", false),
        (19, "fixture-operation", "another-workspace", false),
    ] {
        let response = FencedReceipt::<_, ()>::new(
            fence,
            RemoveWorkspaceReceipt {
                rt_op_id: operation.into(),
                workspace_id: workspace.into(),
            },
        );
        assert_eq!(
            removal_receipt_matches(request.request_identity(), response.reply_evidence()),
            matches
        );
    }
}
