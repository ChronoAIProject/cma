//! Authorization and receipt qualification for the prepared Sandbox hierarchy.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_create_rules_spec.rs");

use super::bootstrap_rules::commit_valid;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedAdoption<'a> {
    pub prepared_claim_execution: bool,
    pub provisioning: bool,
    pub claimed: bool,
    pub sandbox: &'a str,
    pub target: &'a str,
    pub reservation: &'a str,
    pub home_matches: bool,
    pub installed: Option<&'a str>,
    pub admitted_installation: Option<&'a str>,
    pub credential_generation: Option<u64>,
}

// Rule — Adopt only the claimed reservation of the exact admitted provisioning Sandbox, with its original Home, installed request and generation-one credential.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_adoption_rule(facts, result)))]
pub fn prepared_adoption(facts: PreparedAdoption<'_>) -> bool {
    facts.prepared_claim_execution
        && facts.provisioning
        && facts.claimed
        && facts.target == facts.sandbox
        && facts.reservation == facts.sandbox
        && facts.home_matches
        && facts.installed.is_some()
        && facts.installed == facts.admitted_installation
        && facts.credential_generation == Some(1)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedReceipt<'a> {
    pub fence: u64,
    pub expected_fence: u64,
    pub operation: &'a str,
    pub expected_operation: &'a str,
    pub agent_matches: bool,
    pub commit: &'a str,
    pub expected_commit: &'a str,
    pub worktree: &'a str,
    pub expected_worktree: &'a str,
    pub branch: &'a str,
    pub expected_branch: &'a str,
    pub home: &'a str,
    pub expected_home: &'a str,
    pub conversation_matches: bool,
    pub output_present: bool,
}

// Rule — A Create receipt binds the original Agent resources and its conversation to the admitted operation and a non-nil output stream.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_create_receipt_rule(facts, result)))]
pub fn prepared_create_receipt(facts: PreparedReceipt<'_>) -> bool {
    facts.fence == facts.expected_fence
        && facts.operation == facts.expected_operation
        && facts.agent_matches
        && facts.commit == facts.expected_commit
        && facts.worktree == facts.expected_worktree
        && facts.branch == facts.expected_branch
        && facts.home == facts.expected_home
        && facts.conversation_matches
        && facts.output_present
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedRuntime {
    pub workspace_ready: bool,
    pub generation: Option<u64>,
    pub retained_generation: Option<u64>,
    pub admitted_generation: u64,
    pub runtime_matches: bool,
    pub version_matches: bool,
    pub boot_matches: bool,
}

// Rule — The ready Workspace still uses the exact admitted runtime, generation, version and boot from the retained reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_runtime_rule(facts, result)))]
pub fn prepared_runtime(facts: PreparedRuntime) -> bool {
    facts.workspace_ready
        && facts.generation == Some(facts.admitted_generation)
        && facts.generation == facts.retained_generation
        && facts.runtime_matches
        && facts.version_matches
        && facts.boot_matches
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedWorkspaceIdentity<'a> {
    pub fence: u64,
    pub operation: &'a str,
    pub workspace: &'a str,
    pub name: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedWorkspaceReceipt<'a> {
    pub expected: PreparedWorkspaceIdentity<'a>,
    pub observed: PreparedWorkspaceIdentity<'a>,
    pub path: &'a str,
    pub commit: &'a [u8],
    pub retained_commit: Option<&'a [u8]>,
    pub source_commit: Option<&'a str>,
    pub setup_count: usize,
}

// Rule — The empty prepared Workspace records only the exact admitted receipt with a valid unchanged commit and no source or setup effects.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_workspace_receipt_rule(facts, result)))]
pub fn prepared_workspace_receipt(facts: PreparedWorkspaceReceipt<'_>) -> bool {
    facts.expected.fence == facts.observed.fence
        && facts.expected.operation == facts.observed.operation
        && facts.expected.workspace == facts.observed.workspace
        && facts.expected.name == facts.observed.name
        && facts.path == "/home/cma/workspace"
        && commit_valid(facts.commit)
        && facts.source_commit.is_none()
        && facts.setup_count == 0
        && match facts.retained_commit {
            None => true,
            Some(retained) => {
                retained.len() == facts.commit.len()
                    && crate::rules::byte_prefix(facts.commit, retained)
            }
        }
}

// Rule — A prepared session probe needs a named operation and a positive original fence covered by the current write fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_session_authority_rule(operation, origin, write, result)))]
pub fn prepared_session_authority(operation: &str, origin: u64, write: u64) -> bool {
    !operation.is_empty() && origin > 0 && write >= origin
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreparedCompletion {
    Publish,
    KeepOriginal,
    Retire,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompletionSchedule {
    pub action: PreparedCompletion,
    pub delay_seconds: u64,
}

// Rule — Publish a successful step with its Ready delay, retain retryable initial preparation for five seconds, or schedule retirement after thirty seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_completion_rule(outcome, result)))]
pub fn prepared_completion(outcome: Result<bool, (bool, bool)>) -> CompletionSchedule {
    let (action, delay_seconds) = match outcome {
        Ok(true) => (PreparedCompletion::Publish, 5),
        Ok(false) => (PreparedCompletion::Publish, 0),
        Err((true, true)) => (PreparedCompletion::KeepOriginal, 5),
        Err(_) => (PreparedCompletion::Retire, 30),
    };
    CompletionSchedule {
        action,
        delay_seconds,
    }
}

// Rule — Transport unavailability can retry either probe stage. A pending Claim can retry only the runtime observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_probe_retry_rule(runtime, unavailable, pending_claim, result)))]
pub fn prepared_probe_retry(runtime: bool, unavailable: bool, pending_claim: bool) -> bool {
    unavailable || runtime && pending_claim
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateFailure {
    CustodyLost,
    Fatal,
    Retry,
}

// Rule — Startup exhaustion takes precedence over retryability, and a stale fence always loses custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures create_failure_rule(stale, exhausted, retryable, result)))]
pub fn create_failure(stale: bool, exhausted: bool, retryable: bool) -> CreateFailure {
    if stale {
        CreateFailure::CustodyLost
    } else if exhausted || !retryable {
        CreateFailure::Fatal
    } else {
        CreateFailure::Retry
    }
}

// Rule — Create retry delay doubles from 250 milliseconds and caps at two seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures create_retry_millis_rule(attempt, result)))]
pub fn create_retry_millis(attempt: u32) -> u64 {
    match attempt {
        0 => 250,
        1 => 500,
        2 => 1_000,
        _ => 2_000,
    }
}

// Rule — Prepared inspection must identify the exact retained Sandbox runtime at running generation one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_native_observation_rule(handle, observed_sandbox, sandbox, generation, running, result)))]
pub fn prepared_observation(
    handle: bool,
    observed_sandbox: &str,
    sandbox: &str,
    generation: u64,
    running: bool,
) -> bool {
    handle && observed_sandbox == sandbox && generation == 1 && running
}

// Rule — Prepared runtime processes have the original boot, no credential or restore, completed admitted installation and the exact process count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_process_ready_rule(boot_matches, credential_ready, restore_pending, installed, installation_ready, processes, expected, result)))]
pub fn prepared_process_ready(
    boot_matches: bool,
    credential_ready: bool,
    restore_pending: bool,
    installed: bool,
    installation_ready: bool,
    processes: usize,
    expected: usize,
) -> bool {
    boot_matches
        && !credential_ready
        && !restore_pending
        && (!installed || installation_ready)
        && processes == expected
}

// Rule — The ordinary prepared environment is empty; Machine has exactly the original marker and a pinned runtime image.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_environment_rule(count, first, image, result)))]
pub fn prepared_environment(count: usize, first: Option<(&str, &str)>, image: bool) -> bool {
    if count == 0 {
        return true;
    }
    count == 1
        && image
        && match first {
            Some((name, value)) => name == "CMA_MACHINE_INCLUDED" && value == "1",
            None => false,
        }
}
