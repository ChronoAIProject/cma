use cma_runtime_wire::fenced::{reply_view, request_view};
use cma_runtime_wire::CommandReceipt;
use crate::workspace::initialization_result;

verus! {

pub open spec fn borrowed_string(raw: &Option<String>, viewed: Option<&str>) -> bool {
    match (raw, viewed) {
        (Some(text), Some(view)) => text@ == view@,
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn projected_command(raw: CommandReceipt, projected: Command<'_>) -> bool {
    &&& raw.index == projected.index
    &&& raw.exit_code == projected.exit_code
    &&& raw.stdout_sha256@ == projected.stdout_sha256@
    &&& raw.stderr_sha256@ == projected.stderr_sha256@
}

pub open spec fn projected_prefix(raw: Seq<CommandReceipt>, projected: Seq<Command<'_>>) -> bool {
    &&& projected.len() <= raw.len()
    &&& forall|i: int| 0 <= i < projected.len() ==> projected_command(raw[i], #[trigger] projected[i])
}

pub open spec fn projected_commands(raw: Seq<CommandReceipt>, projected: Seq<Command<'_>>) -> bool {
    raw.len() == projected.len() && projected_prefix(raw, projected)
}

pub open spec fn runtime_source(raw: &WorkspaceSource, projected: Source<'_>) -> bool {
    ||| raw matches WorkspaceSource::RepositorySnapshot { reference, .. }
        && projected matches Source::Snapshot { reference: view }
        && borrowed_string(reference, view)
    ||| raw matches WorkspaceSource::PublicRepositorySnapshot { commit, .. }
        && projected matches Source::PublicSnapshot { commit: view }
        && commit@ == view@
    ||| (raw is Init || raw is Clone) && projected is Other
}

pub open spec fn runtime_request(
    identity: &RequestIdentity<'_, InitializeWorkspacePayload>, workspace_id: &str, name: &str,
    path: &str, expected: Initialization<'_>,
) -> bool {
    let (fence, request) = request_view(identity);
    &&& expected.request.operation_id@ == request.rt_op_id@
    &&& expected.request.workspace_id@ == request.workspace.workspace_id@
    &&& expected.request.name@ == request.workspace.name@
    &&& expected.request.authority_fence == fence
    &&& expected.workspace_id == workspace_id
    &&& expected.name == name
    &&& expected.path == path
    &&& expected.command_count == request.setup.commands@.len()
    &&& runtime_source(&request.workspace.source, expected.source)
}

pub open spec fn runtime_observation(reply: &RuntimeReply<'_>, observed: Reply<'_>) -> bool {
    match (reply, observed) {
        (RuntimeReply::Receipt(evidence), Reply::Receipt(receipt)) => {
            let (fence, raw) = reply_view(evidence);
            &&& receipt.attempt.operation_id@ == raw.rt_op_id@
            &&& receipt.attempt.workspace_id@ == raw.workspace.workspace_id@
            &&& receipt.attempt.name@ == raw.workspace.name@
            &&& receipt.attempt.authority_fence == fence
            &&& receipt.path@ == raw.workspace.path@
            &&& receipt.resolved_commit@ == raw.workspace.resolved_commit@
            &&& borrowed_string(&raw.workspace.source_commit, receipt.source_commit)
            &&& projected_commands(raw.setup_commands@, receipt.commands@)
        }
        (RuntimeReply::Discard(raw), Reply::Discard(discard)) => {
            &&& discard.operation_id@ == raw.rt_op_id@
            &&& discard.workspace_id@ == raw.workspace_id@
            &&& discard.name@ == raw.name@
            &&& discard.authority_fence == raw.authority_fence
        }
        (RuntimeReply::Stale, Reply::Stale) | (RuntimeReply::Unavailable, Reply::Unavailable) => true,
        _ => false,
    }
}

pub open spec fn runtime_initialization_result(
    identity: &RequestIdentity<'_, InitializeWorkspacePayload>, workspace_id: &str, name: &str,
    path: &str, reply: &RuntimeReply<'_>, result: Outcome,
) -> bool {
    exists|expected: Initialization<'_>, observed: Reply<'_>|
        runtime_request(identity, workspace_id, name, path, expected)
        && runtime_observation(reply, observed)
        && initialization_result(expected, observed, result)
}

}
