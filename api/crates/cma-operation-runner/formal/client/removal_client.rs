use cma_operation_runner::removal::removal_receipt_matches;
use cma_runtime_wire::wire::v4::{RemoveWorkspacePayload, RemoveWorkspaceReceipt};

verus! {

pub fn check_removal_receipt_identity(request: RemoveWorkspacePayload<()>, receipt: RemoveWorkspaceReceipt) {
    let request = FencedRequest::<_, (), ()> {
        authority_fence: 19, request, provenance: None, startup_access_tool: None,
    };
    let receipt = FencedReceipt::<_, ()> {
        authority_fence: 18, receipt, runtime_status: None,
    };
    let valid = removal_receipt_matches(request.request_identity(), receipt.reply_evidence());
    assert(!valid); // checks removal_receipt_result with check_removal_receipt_identity in requires_the_exact_removal_receipt_identity
}

}
