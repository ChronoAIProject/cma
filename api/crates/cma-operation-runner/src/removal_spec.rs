use cma_runtime_wire::fenced::{reply_view, request_view};

verus! {

pub open spec fn removal_receipt_result<S>(
    request: &RequestIdentity<'_, RemoveWorkspacePayload<S>>,
    reply: &ReplyEvidence<'_, RemoveWorkspaceReceipt>,
    result: bool,
) -> bool {
    let (requested_fence, requested) = request_view(request);
    let (received_fence, received) = reply_view(reply);
    result == (received_fence == requested_fence
        && received.rt_op_id@ == requested.rt_op_id@
        && received.workspace_id@ == requested.workspace_id@)
}

}
