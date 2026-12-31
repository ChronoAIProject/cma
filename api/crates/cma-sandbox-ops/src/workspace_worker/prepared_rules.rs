use cma_runtime_wire::{
    runtime::CommandReceipt,
    workspace::{WorkspaceRequest, WorkspaceSetupRequest, WorkspaceSource},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_rules_spec.rs");

// Rule — CLAUDE.md §5, The database is the only authority. Only the initial profile Workspace can claim a prepared transfer, before a separate recovery is recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_transfer_rule(profile_index, recovering, result)))]
pub fn admits_prepared_transfer(profile_index: Option<u16>, recovering: bool) -> bool {
    profile_index == Some(0) && !recovering
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ObservedRuntime<'a> {
    pub handle: &'a str,
    pub sandbox_id: &'a str,
    pub generation: u64,
    pub running: bool,
}

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. Inspect only the current bound Sandbox process and require a recorded boot before qualifying its status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_observation_rule(observed, handle, sandbox_id, generation, has_boot, result)))]
pub fn matches_prepared_observation(
    observed: ObservedRuntime<'_>,
    handle: &str,
    sandbox_id: &str,
    generation: Option<u64>,
    has_boot: bool,
) -> bool {
    observed.handle == handle
        && observed.sandbox_id == sandbox_id
        && Some(observed.generation) == generation
        && observed.running
        && has_boot
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreparedReadiness {
    Ready,
    InvalidIdentity,
    Unavailable,
}

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. Invalid identity outranks readiness flags. A replaced process or an unsettled installation cannot publish a prepared Workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_readiness_rule(process_matches, installed, credentialed, restoring, result)))]
pub fn prepared_readiness(
    process_matches: Option<bool>,
    installed: bool,
    credentialed: bool,
    restoring: bool,
) -> PreparedReadiness {
    match process_matches {
        None => PreparedReadiness::InvalidIdentity,
        Some(true) if installed && credentialed && !restoring => PreparedReadiness::Ready,
        Some(_) => PreparedReadiness::Unavailable,
    }
}

/// Source classes that determine whether prepared initialization may publish.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreparedPublicationSource {
    Empty,
    Repository,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedOperationNames {
    pub prepare: String,
    pub setup: String,
}

// Rule — Require the retained execution and bind both phase names to the complete Workspace ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_publication_inputs_rule(workspace_id, execution, result)))]
pub fn prepared_publication_inputs<Execution>(
    workspace_id: &str,
    execution: Option<Execution>,
) -> Option<(Execution, PreparedOperationNames)> {
    let execution = execution?;
    let mut prepare = String::new();
    prepare.push_str("workspace:");
    prepare.push_str(workspace_id);
    let mut setup = prepare.clone();
    prepare.push_str(":prepare:v1");
    setup.push_str(":setup:v1");
    Some((execution, PreparedOperationNames { prepare, setup }))
}

// Rule — CLAUDE.md §5, The database is the only authority. A transfer substitutes only for an empty initialization with no preparation or credential commands and exact receipts for both effects.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_publication_rule(source, preparation_count, credential_count, prepare_receipt, setup_receipt, result)))]
pub fn admits_prepared_publication(
    source: PreparedPublicationSource,
    preparation_count: usize,
    credential_count: usize,
    prepare_receipt: bool,
    setup_receipt: bool,
) -> bool {
    matches!(source, PreparedPublicationSource::Empty)
        && preparation_count == 0
        && credential_count == 0
        && prepare_receipt
        && setup_receipt
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkspaceReceiptKey<'a> {
    pub operation_id: &'a str,
    pub request_sha256: &'a str,
    pub workspace_id: &'a str,
}

// Rule — CLAUDE.md §5, The database is the only authority. A receipt is evidence only for the same operation, request bytes and Workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_receipt_key_rule(expected, observed, result)))]
pub fn same_workspace_receipt_key(
    expected: WorkspaceReceiptKey<'_>,
    observed: WorkspaceReceiptKey<'_>,
) -> bool {
    expected.operation_id == observed.operation_id
        && expected.request_sha256 == observed.request_sha256
        && expected.workspace_id == observed.workspace_id
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreparedSource<'a> {
    UnpinnedRepository,
    ConnectedRepository(Option<&'a str>),
    PublicSnapshot(&'a str),
    NoSourceCommit,
}

// Rule — CLAUDE.md §5, The database is the only authority. A tree receipt binds the requested name and path, a resolved commit and the exact source assertion for that request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_tree_rule(name, path, observed_name, observed_path, resolved, source, recorded, result)))]
pub fn matches_prepared_tree(
    name: &str,
    path: &str,
    observed_name: &str,
    observed_path: &str,
    resolved: &str,
    source: PreparedSource<'_>,
    recorded: Option<&str>,
) -> bool {
    if name != observed_name || path != observed_path || !valid_commit(resolved.as_bytes()) {
        return false;
    }
    match source {
        PreparedSource::UnpinnedRepository => match recorded {
            Some(commit) => valid_commit(commit.as_bytes()),
            None => false,
        },
        PreparedSource::ConnectedRepository(reference) => match recorded {
            Some(commit) => valid_commit(commit.as_bytes()) && recorded == reference,
            None => false,
        },
        PreparedSource::PublicSnapshot(commit) => recorded == Some(commit),
        PreparedSource::NoSourceCommit => recorded.is_none(),
    }
}

/// Fields read from the exact provider prepare receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedTreeReceipt<'a> {
    pub key: WorkspaceReceiptKey<'a>,
    pub name: &'a str,
    pub path: &'a str,
    pub resolved_commit: &'a str,
    pub source_commit: Option<&'a str>,
}

// Rule — CLAUDE.md §5, The database is the only authority. Qualify the receipt against the original prepare request, the stored checkout path and the exact source policy.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_receive_rule(request, path, receipt, result)))]
pub fn matches_prepared_receipt(
    request: &WorkspaceRequest,
    path: &str,
    receipt: PreparedTreeReceipt<'_>,
) -> bool {
    let expected = WorkspaceReceiptKey {
        operation_id: request.operation_id.as_str(),
        request_sha256: request.request_sha256.as_str(),
        workspace_id: request.workspace_id.as_str(),
    };
    if !same_workspace_receipt_key(expected, receipt.key) {
        return false;
    }
    let source = match &request.source {
        WorkspaceSource::RepositorySnapshot { reference, .. } => {
            match (request.repository_connection_id.is_some(), reference) {
                (true, Some(reference)) => {
                    PreparedSource::ConnectedRepository(Some(reference.as_str()))
                }
                (true, None) => PreparedSource::ConnectedRepository(None),
                (false, _) => PreparedSource::UnpinnedRepository,
            }
        }
        WorkspaceSource::PublicRepositorySnapshot { commit, .. } => {
            PreparedSource::PublicSnapshot(commit.as_str())
        }
        _ => PreparedSource::NoSourceCommit,
    };
    matches_prepared_tree(
        request.name.as_str(),
        path,
        receipt.name,
        receipt.path,
        receipt.resolved_commit,
        source,
        receipt.source_commit,
    )
}

// Rule — CLAUDE.md §5, The database is the only authority. A stored digest is the prescribed number of ASCII hex bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_hex_rule(value, length, result)))]
pub fn workspace_hex(value: &[u8], length: usize) -> bool {
    if value.len() != length {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= value.len(), value.len() == length,
            forall |i: int| 0 <= i < index ==> workspace_hex_digit(#[trigger] value@[i]),
        decreases value.len() - index,
    ))]
    while index < value.len() {
        let byte = value[index];
        if !byte.is_ascii_digit()
            && !(b'a'..=b'f').contains(&byte)
            && !(b'A'..=b'F').contains(&byte)
        {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — CLAUDE.md §5, The database is the only authority. A resolved Git object ID is a 40- or 64-byte hexadecimal value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_commit_rule(bytes@, result)))]
pub fn valid_commit(bytes: &[u8]) -> bool {
    (bytes.len() == 40 || bytes.len() == 64) && workspace_hex(bytes, bytes.len())
}

// Rule — CLAUDE.md §5, The database is the only authority. Both receipt stream digests use 64 ASCII hex bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_sha256_rule(value@, result)))]
pub fn valid_sha256(value: &[u8]) -> bool {
    workspace_hex(value, 64)
}

// Rule — CLAUDE.md §5, The database is the only authority. Every requested setup command has a receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_command_count_rule(requested, reported, result)))]
pub fn matches_prepared_command_count(requested: usize, reported: usize) -> bool {
    requested == reported
}

// Rule — CLAUDE.md §5, The database is the only authority. A setup command must have succeeded in its original position, with a complete digest for each stream.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_command_rule(position, index, exit_code, stdout@, stderr@, result)))]
pub fn matches_prepared_command(
    position: usize,
    index: u32,
    exit_code: i32,
    stdout: &[u8],
    stderr: &[u8],
) -> bool {
    position as u64 % 0x1_0000_0000 == index as u64
        && exit_code == 0
        && valid_sha256(stdout)
        && valid_sha256(stderr)
}

// Rule — CLAUDE.md §5, The database is the only authority. A setup receipt binds the exact request and contains a successful proof at every original command index.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_setup_rule(request, observed, commands, result)))]
pub fn matches_prepared_setup(
    request: &WorkspaceSetupRequest,
    observed: WorkspaceReceiptKey<'_>,
    commands: &[CommandReceipt],
) -> bool {
    let expected = WorkspaceReceiptKey {
        operation_id: request.operation_id.as_str(),
        request_sha256: request.request_sha256.as_str(),
        workspace_id: request.workspace_id.as_str(),
    };
    if !same_workspace_receipt_key(expected, observed)
        || !matches_prepared_command_count(request.commands.len(), commands.len())
    {
        return false;
    }

    let mut position = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant position <= commands.len(),
            forall |i: int| 0 <= i < position ==> prepared_command_at(i, #[trigger] commands@[i]),
        decreases commands.len() - position,
    ))]
    while position < commands.len() {
        let command = &commands[position];
        if !matches_prepared_command(
            position,
            command.index,
            command.exit_code,
            command.stdout_sha256.as_str().as_bytes(),
            command.stderr_sha256.as_str().as_bytes(),
        ) {
            return false;
        }
        position += 1;
    }
    true
}
