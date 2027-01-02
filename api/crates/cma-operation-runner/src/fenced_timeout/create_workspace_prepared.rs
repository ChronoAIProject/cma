//! Prepared Workspace transfer and fresh runtime receipt decisions.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_workspace_prepared_spec.rs");

// Rule — Only the first declared profile Workspace without prepare recovery can read a durable prepared completion.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures prepared_transfer_open_result(slot, recovery_present, allowed)))]
pub fn prepared_transfer_open(slot: Option<u16>, recovery_present: bool) -> bool {
    slot == Some(0) && !recovery_present
}

/// A read during prepared discovery either returns the exact next input or falls through.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreparedRead<T, E> {
    Continue(T),
    Ordinary,
    Error(E),
}

// Rule — Absent observations fall through, failed reads preserve their errors, and present observations advance with that exact value.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures prepared_transfer_read_result(observed, action)))]
pub fn prepared_transfer_read<T, E>(observed: Result<Option<T>, E>) -> PreparedRead<T, E> {
    match observed {
        Ok(Some(value)) => PreparedRead::Continue(value),
        Ok(None) => PreparedRead::Ordinary,
        Err(error) => PreparedRead::Error(error),
    }
}

// Rule — A completed prepared branch settles the attempt even if its completion scheduled a retry; a failed completion retains the exact store error.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures prepared_transfer_settlement_result(observed, settled)))]
pub fn prepared_transfer_settlement<E>(observed: Result<(), E>) -> Result<bool, E> {
    match observed {
        Ok(()) => Ok(true),
        Err(error) => Err(error),
    }
}

/// Decision after the fresh inspection, before constructing requests.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreparedCompletionOpening<T, E> {
    RetryInspection(E),
    MissingExecution,
    Validate(T),
}

// Rule — A failed inspection always schedules its own retry before a missing execution record can refuse the transfer.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures prepared_completion_open_result(inspection, execution, action)))]
pub fn prepared_completion_open<T, E>(
    inspection: Result<(), E>,
    execution: Option<T>,
) -> PreparedCompletionOpening<T, E> {
    match (inspection, execution) {
        (Err(error), _) => PreparedCompletionOpening::RetryInspection(error),
        (Ok(()), None) => PreparedCompletionOpening::MissingExecution,
        (Ok(()), Some(execution)) => PreparedCompletionOpening::Validate(execution),
    }
}

/// Retained runtime coordinates from the Sandbox binding.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedBinding<'a> {
    pub runtime: &'a str,
    pub generation: Option<u64>,
    pub boot: Option<&'a str>,
}

/// Provider observation before checking the retained process identity.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedRuntime<'a> {
    pub handle: &'a str,
    pub sandbox: &'a str,
    pub generation: u64,
    pub running: bool,
}

/// Installation, credential and restoration observations from the same runtime status.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedStatus {
    pub installation_ready: bool,
    pub credential_ready: bool,
    pub restore_pending: bool,
}

/// Process validation result supplied only after matching the outer runtime observation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PreparedProcess {
    Unread,
    Invalid,
    Foreign,
    Same,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparedInspectionAction {
    MissingBinding,
    MissingStatus,
    Unavailable,
    CheckProcess,
    InvalidIdentity,
    Ready,
}

// Rule — A prepared runtime must retain its exact binding and a running observation before process validation. Invalid identity precedes readiness failure, and only the same ready process can transfer.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures prepared_inspection_action_result(sandbox, binding, observed, status, process, action)))]
pub fn prepared_inspection_action(
    sandbox: &str,
    binding: Option<PreparedBinding<'_>>,
    observed: PreparedRuntime<'_>,
    status: Option<PreparedStatus>,
    process: PreparedProcess,
) -> PreparedInspectionAction {
    let Some(binding) = binding else {
        return PreparedInspectionAction::MissingBinding;
    };
    let Some(status) = status else {
        return PreparedInspectionAction::MissingStatus;
    };
    if observed.handle != binding.runtime
        || observed.sandbox != sandbox
        || Some(observed.generation) != binding.generation
        || !observed.running
        || binding.boot.is_none()
    {
        return PreparedInspectionAction::Unavailable;
    }
    match process {
        PreparedProcess::Unread => PreparedInspectionAction::CheckProcess,
        PreparedProcess::Invalid => PreparedInspectionAction::InvalidIdentity,
        PreparedProcess::Foreign => PreparedInspectionAction::Unavailable,
        PreparedProcess::Same => {
            if status.installation_ready && status.credential_ready && !status.restore_pending {
                PreparedInspectionAction::Ready
            } else {
                PreparedInspectionAction::Unavailable
            }
        }
    }
}

/// Operation, immutable request digest and Workspace in a prepared receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedStepIdentity<'a> {
    pub operation: &'a str,
    pub request_digest: &'a str,
    pub workspace: &'a str,
}

/// The source actually submitted to the legacy prepare receiver.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PreparedSource<'a> {
    Snapshot {
        reference: Option<&'a str>,
        connected: bool,
    },
    PublicSnapshot {
        commit: &'a str,
    },
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedDirectoryRequest<'a> {
    pub identity: PreparedStepIdentity<'a>,
    pub name: &'a str,
    pub source: PreparedSource<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedDirectoryReceipt<'a> {
    pub identity: PreparedStepIdentity<'a>,
    pub name: &'a str,
    pub path: &'a str,
    pub resolved_commit: &'a str,
    pub source_commit: Option<&'a str>,
}

// Rule — A prepared directory receipt must bind the exact immutable request and checkout, with a valid resolved commit and source-specific receipt evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures prepared_directory_receipt_result(request, observed, path, valid)))]
pub fn prepared_directory_receipt_matches(
    request: PreparedDirectoryRequest<'_>,
    observed: PreparedDirectoryReceipt<'_>,
    path: &str,
) -> bool {
    use crate::workspace::rules::valid_hex;
    request.identity.operation == observed.identity.operation
        && request.identity.request_digest == observed.identity.request_digest
        && request.identity.workspace == observed.identity.workspace
        && request.name == observed.name
        && observed.path == path
        && valid_hex(observed.resolved_commit, true)
        && match request.source {
            PreparedSource::Snapshot {
                reference,
                connected,
            } => {
                let Some(commit) = observed.source_commit else {
                    return false;
                };
                valid_hex(commit, true)
                    && (!connected || matches!(reference, Some(pin) if pin == commit))
            }
            PreparedSource::PublicSnapshot { commit } => {
                matches!(observed.source_commit, Some(recorded) if recorded == commit)
            }
            PreparedSource::Other => observed.source_commit.is_none(),
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedSetupRequest<'a> {
    pub identity: PreparedStepIdentity<'a>,
    pub command_count: usize,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedSetupReceipt<'a> {
    pub identity: PreparedStepIdentity<'a>,
    pub commands: &'a [crate::workspace::Command<'a>],
}

// Rule — A prepared setup receipt must match the exact setup request and contain one valid successful receipt per requested command in order.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures prepared_setup_receipt_result(request, observed, valid)))]
pub fn prepared_setup_receipt_matches(
    request: PreparedSetupRequest<'_>,
    observed: PreparedSetupReceipt<'_>,
) -> bool {
    if request.identity.operation != observed.identity.operation
        || request.identity.request_digest != observed.identity.request_digest
        || request.identity.workspace != observed.identity.workspace
        || request.command_count != observed.commands.len()
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= observed.commands@.len(),
        request.command_count == observed.commands@.len(),
        prepared_identity_fields(request.identity) == prepared_identity_fields(observed.identity),
        prepared_commands_prefix(observed.commands@, index as int),
        decreases observed.commands@.len() - index,
    ))]
    while index < observed.commands.len() {
        let command = observed.commands[index];
        if command.index != index as u32
            || command.exit_code != 0
            || !crate::workspace::rules::valid_hex(command.stdout_sha256, false)
            || !crate::workspace::rules::valid_hex(command.stderr_sha256, false)
        {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Transfer requires an empty Workspace, no preparation or credential commands, and both exact receipt bodies.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures prepared_completion_receipts_result(empty_source, credential_count, path, directory, directory_receipt, setup, setup_receipt, valid)))]
pub fn prepared_completion_receipts_match(
    empty_source: bool,
    credential_count: usize,
    path: &str,
    directory: PreparedDirectoryRequest<'_>,
    directory_receipt: PreparedDirectoryReceipt<'_>,
    setup: PreparedSetupRequest<'_>,
    setup_receipt: PreparedSetupReceipt<'_>,
) -> bool {
    empty_source
        && setup.command_count == 0
        && credential_count == 0
        && prepared_directory_receipt_matches(directory, directory_receipt, path)
        && prepared_setup_receipt_matches(setup, setup_receipt)
}

/// Effect ports for discovery and settlement of an already prepared Workspace.
pub trait PreparedTransferPort: Sync {
    type Parent: Send + Sync;
    type Completion: Send;
    type Error: Send;

    fn read_parent(
        &self,
    ) -> impl std::future::Future<Output = Result<Option<Self::Parent>, Self::Error>> + Send;
    fn read_completion(
        &self,
        parent: &Self::Parent,
    ) -> impl std::future::Future<Output = Result<Option<Self::Completion>, Self::Error>> + Send;
    fn complete(
        &self,
        parent: &Self::Parent,
        completion: Self::Completion,
    ) -> impl std::future::Future<Output = Result<(), Self::Error>> + Send;
}

// formal: blocked — Execute the prepared discovery read and settlement actions in their selected order. | create_workspace_prepared::prepared_transfer_records_read_completion_order
pub async fn transfer_prepared<P: PreparedTransferPort>(
    port: &P,
    profile_slot: Option<u16>,
    recovery_present: bool,
) -> Result<bool, P::Error> {
    if !prepared_transfer_open(profile_slot, recovery_present) {
        return Ok(false);
    }
    let parent = match prepared_transfer_read(port.read_parent().await) {
        PreparedRead::Continue(parent) => parent,
        PreparedRead::Ordinary => return Ok(false),
        PreparedRead::Error(error) => return Err(error),
    };
    let completion = match prepared_transfer_read(port.read_completion(&parent).await) {
        PreparedRead::Continue(completion) => completion,
        PreparedRead::Ordinary => return Ok(false),
        PreparedRead::Error(error) => return Err(error),
    };
    prepared_transfer_settlement(port.complete(&parent, completion).await)
}

// Rule — Reading prepared runtime authority starts only with a present retained binding and preserves that exact binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_inspection_binding_result(binding, result)))]
pub fn prepared_inspection_binding<T>(binding: Option<T>) -> Result<T, PreparedInspectionAction> {
    match binding {
        Some(binding) => Ok(binding),
        None => Err(PreparedInspectionAction::MissingBinding),
    }
}

// Rule — Process validation distinguishes invalid identity, a different valid process, and the same valid process.
#[cfg_attr(verus_keep_ghost, verus_spec(process => ensures prepared_process_observation_result(observed, process)))]
pub fn prepared_process_observation<E>(observed: Result<bool, E>) -> PreparedProcess {
    match observed {
        Err(_) => PreparedProcess::Invalid,
        Ok(false) => PreparedProcess::Foreign,
        Ok(true) => PreparedProcess::Same,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PreparedInspectionContinuation<T> {
    Check(T),
    Finish(PreparedInspectionAction),
}

// Rule — Only a selected process check may read the actual status. A missing status refuses, and every other first inspection answer is retained unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures prepared_inspection_continuation_result(action, status, next)))]
pub fn prepared_inspection_continuation<T>(
    action: PreparedInspectionAction,
    status: Option<T>,
) -> PreparedInspectionContinuation<T> {
    match action {
        PreparedInspectionAction::CheckProcess => match status {
            Some(status) => PreparedInspectionContinuation::Check(status),
            None => PreparedInspectionContinuation::Finish(PreparedInspectionAction::MissingStatus),
        },
        other => PreparedInspectionContinuation::Finish(other),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PreparedInspectionRefusal {
    Rejected(&'static str),
    Unavailable(&'static str),
}

// Rule — The final inspection decision returns success only for Ready and preserves the exact rejection or unavailable diagnostic for every other action.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_inspection_reply_result(action, result)))]
pub fn prepared_inspection_reply(
    action: PreparedInspectionAction,
) -> Result<(), PreparedInspectionRefusal> {
    use PreparedInspectionRefusal::{Rejected, Unavailable};
    match action {
        PreparedInspectionAction::MissingBinding => Err(Rejected("prepared runtime missing")),
        PreparedInspectionAction::MissingStatus => Err(Rejected("prepared runtime status missing")),
        PreparedInspectionAction::InvalidIdentity => {
            Err(Rejected("prepared runtime identity invalid"))
        }
        PreparedInspectionAction::Ready => Ok(()),
        PreparedInspectionAction::Unavailable | PreparedInspectionAction::CheckProcess => {
            Err(Unavailable("prepared Workspace runtime is no longer ready"))
        }
    }
}
