//! Bind decoded runtime evidence to the Workspace outcome decision.

use cma_runtime_wire::fenced::{ReplyEvidence, RequestIdentity};
use cma_runtime_wire::wire::v4::{
    InitializeWorkspaceFailureEvidence, InitializeWorkspacePayload, InitializeWorkspaceReceipt,
};
use cma_runtime_wire::WorkspaceSource;

use super::{
    classify_initialization, Attempt, Command, Initialization, Outcome, Receipt, Reply, Source,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_spec.rs");

/// The runtime result after decoding and matching the adapter error category.
///
/// ```compile_fail,E0308
/// use cma_operation_runner::workspace::runtime::RuntimeReply;
/// use cma_runtime_wire::fenced::FencedRequest;
/// use cma_runtime_wire::wire::v4::InitializeWorkspaceReceipt;
///
/// fn use_request_as_reply(request: &FencedRequest<InitializeWorkspaceReceipt, (), ()>) {
///     let _ = RuntimeReply::Receipt(request.request_identity());
/// }
/// ```
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RuntimeReply<'a> {
    Stale,
    Discard(&'a InitializeWorkspaceFailureEvidence),
    Receipt(ReplyEvidence<'a, InitializeWorkspaceReceipt>),
    Unavailable,
}

// Rule — Confirm the exact raw discard or completing receipt for the admitted request and current Workspace. A stale error conflicts and an unmatched error remains unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_initialization_result(&identity, workspace_id, name, path, &reply, result)))]
pub fn classify_runtime_initialization(
    identity: RequestIdentity<'_, InitializeWorkspacePayload>,
    workspace_id: &str,
    name: &str,
    path: &str,
    reply: RuntimeReply<'_>,
) -> Outcome {
    let (request_fence, request) = identity.parts();
    let plan = &request.workspace;
    let source = match &plan.source {
        WorkspaceSource::RepositorySnapshot { reference, .. } => Source::Snapshot {
            reference: match reference {
                Some(value) => Some(value.as_str()),
                None => None,
            },
        },
        WorkspaceSource::PublicRepositorySnapshot { commit, .. } => Source::PublicSnapshot {
            commit: commit.as_str(),
        },
        WorkspaceSource::Clone { .. } | WorkspaceSource::Init => Source::Other,
    };
    let expected = Initialization {
        request: Attempt {
            operation_id: request.rt_op_id.as_str(),
            workspace_id: plan.workspace_id.as_str(),
            name: plan.name.as_str(),
            authority_fence: request_fence,
        },
        workspace_id,
        name,
        path,
        source,
        command_count: request.setup.commands.len(),
    };
    let commands;
    let observed = match &reply {
        RuntimeReply::Stale => Reply::Stale,
        RuntimeReply::Discard(proof) => Reply::Discard(Attempt {
            operation_id: proof.rt_op_id.as_str(),
            workspace_id: proof.workspace_id.as_str(),
            name: proof.name.as_str(),
            authority_fence: proof.authority_fence,
        }),
        RuntimeReply::Receipt(evidence) => {
            let (reply_fence, received) = evidence.parts();
            let prepared = &received.workspace;
            let raw_commands = received.setup_commands.as_slice();
            let mut projected = Vec::with_capacity(raw_commands.len());
            let mut index = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(invariant index <= raw_commands.len(), projected.len() == index, projected_prefix(raw_commands@, projected@), decreases raw_commands.len() - index))]
            while index < raw_commands.len() {
                let command = &raw_commands[index];
                projected.push(Command {
                    index: command.index,
                    exit_code: command.exit_code,
                    stdout_sha256: command.stdout_sha256.as_str(),
                    stderr_sha256: command.stderr_sha256.as_str(),
                });
                index += 1;
            }
            commands = projected;
            Reply::Receipt(Receipt {
                attempt: Attempt {
                    operation_id: received.rt_op_id.as_str(),
                    workspace_id: prepared.workspace_id.as_str(),
                    name: prepared.name.as_str(),
                    authority_fence: reply_fence,
                },
                path: prepared.path.as_str(),
                resolved_commit: prepared.resolved_commit.as_str(),
                source_commit: match &prepared.source_commit {
                    Some(value) => Some(value.as_str()),
                    None => None,
                },
                commands: commands.as_slice(),
            })
        }
        RuntimeReply::Unavailable => Reply::Unavailable,
    };
    classify_initialization(expected, observed)
}
