//! Validation of the retained Worktree recovery archive.

use crate::fenced_timeout::start_agent_rules::startup_checkout_detail_offset;
use cma_sandbox_domain::{SandboxModelError, status::WorktreeStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_worktree_recovery_spec.rs");

/// Rule — Recovery operation identifiers use one to 128 original ASCII bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures recovery_operation_result(value, valid)))]
pub fn recovery_operation_valid(value: &[u8]) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool => ensures valid == recovery_operation_byte(*byte)))]
            |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'_' | b'-'),
        )
}

/// Rule — Only the exact numbered runtime checkout refusal is numbered.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures recovery_numbered_failure_result(class, detail, valid)))]
pub fn recovery_numbered_failure(class: &str, detail: &[u8]) -> bool {
    class == "agent_runtime_rejected" && startup_checkout_detail_offset(detail).is_some()
}

/// Rule — Accept the original indeterminate checkout or the numbered retained checkout.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures recovery_indeterminate_failure_result(class, detail, valid)))]
pub fn recovery_indeterminate_failure(class: &str, detail: &[u8]) -> bool {
    class == "agent_runtime_rejected"
        && (detail.starts_with(b"runtime_mutation_outcome_unknown: ")
            || startup_checkout_detail_offset(detail).is_some())
}

/// Exact recorded Agent identity and counters against which each old row is checked.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RecoveryAgent<'a> {
    pub id: &'a str,
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub revision: u64,
    pub log_sequence: u64,
    pub next_fence: u64,
}

/// Original Worktree identity, before checking its retained failure and receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RecoveryOriginal<'a> {
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub agent: Option<&'a str>,
    pub status: WorktreeStatus,
    pub revision: u64,
    pub branch: &'a str,
    pub name: &'a str,
    pub base: &'a str,
}

/// Rule — The original parsed admission, requester and failed Worktree must
/// have the exact recorded lineage, branch and nonempty base.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures recovery_original_result(agent, original, admitted, requester, valid)))]
pub fn recovery_original_valid(
    agent: RecoveryAgent<'_>,
    original: RecoveryOriginal<'_>,
    admitted: Option<u64>,
    requester: &str,
) -> bool {
    if !(admitted.is_some()
        && !requester.is_empty()
        && original.workspace == agent.workspace
        && original.sandbox == agent.sandbox
        && original.owner == agent.owner
        && matches!(original.agent, Some(id) if id == agent.id)
        && matches!(original.status, WorktreeStatus::Failed)
        && original.revision > 0)
    {
        return false;
    }
    let mut branch = "cma/".to_owned();
    branch.push_str(original.name);
    original.branch == branch.as_str() && !original.base.is_empty()
}

/// Rule — Original Agent revision and next fence are positive and strictly older;
/// the original log sequence may equal the retained sequence and the
/// successor must differ from the original.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures recovery_counters_result(agent, revision, log_sequence, next_fence, current, valid)))]
pub fn recovery_counters_valid(
    agent: RecoveryAgent<'_>,
    revision: u64,
    log_sequence: u64,
    next_fence: u64,
    current: RecoveryLink<'_>,
) -> bool {
    revision > 0
        && revision < agent.revision
        && log_sequence <= agent.log_sequence
        && next_fence > 0
        && next_fence < agent.next_fence
        && current.successor != current.original
}

/// Rule — A recorded path identifies a nonempty workspace between the exact
/// Sandbox Home prefix and the original Worktree name and directory suffix.
/// Return its exact byte offsets to the caller.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_workspace_result(path, home, name, result)))]
pub fn recovery_workspace(path: &[u8], home: &[u8], name: &[u8]) -> Option<(usize, usize)> {
    let directory: &[u8] = b"/.worktrees/";
    if !path.starts_with(home) || path.len() - home.len() <= name.len() {
        return None;
    }
    let name_at = path.len() - name.len();
    if !path.ends_with(name) {
        return None;
    }
    let before = &path[..name_at];
    if before.len() - home.len() <= directory.len() || !before.ends_with(directory) {
        return None;
    }
    Some((home.len(), name_at - directory.len()))
}

/// Rule — A cleanup receipt must name the precise original add operation.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures recovery_receipt_operation_result(operation, workspace, name, valid)))]
pub fn recovery_receipt_operation_matches(operation: &str, workspace: &str, name: &str) -> bool {
    let mut expected = "worktree:".to_owned();
    expected.push_str(workspace);
    expected.push_str(":");
    expected.push_str(name);
    expected.push_str(":add:v1");
    operation == expected.as_str()
}

/// The exact operation and Worktree identities stored in one attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RecoveryLink<'a> {
    pub operation: &'a str,
    pub original: &'a str,
    pub successor: &'a str,
}

/// Rule — An old operation and original Worktree cannot be repeated or reused
/// as this row's successor. Compare the actual two archived identities.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures recovery_distinct_result(prior, current, valid)))]
pub fn recovery_distinct(prior: RecoveryLink<'_>, current: RecoveryLink<'_>) -> bool {
    prior.operation != current.operation
        && prior.original != current.original
        && prior.original != current.successor
}

/// Rule — A row must follow its exact predecessor
/// when present, and bind the current Agent Worktree when it is last.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures recovery_edges_result(index, count, current, predecessor, final_worktree, valid)))]
pub fn recovery_edges_valid(
    index: usize,
    count: usize,
    current: RecoveryLink<'_>,
    predecessor: Option<&str>,
    final_worktree: &str,
) -> bool {
    index < count
        && (index == 0 || matches!(predecessor, Some(previous) if previous == current.original))
        && (index + 1 != count || current.successor == final_worktree)
}

/// Rule — Every earlier actual row must pass the supplied comparison. The
/// first refusal ends the scan without examining later rows.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    requires recovery_prefix_answers(prior, compare),
    ensures recovery_prefix_result(prior, compare, valid),
))]
pub fn recovery_prefix_valid<'a, T, F>(prior: &'a [T], compare: F) -> bool
where
    F: Fn(&'a T) -> bool,
{
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= prior.len(),
        recovery_prefix_answers(prior, compare),
        recovery_prefix_matches(prior, compare, index as int),
        decreases prior.len() - index,
    ))]
    while index < prior.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(compare.requires((&prior@[index as int],)));
        }
        if !compare(&prior[index]) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(compare.ensures((&prior@[index as int],), false));
                assert(!compare.ensures((&prior@[index as int],), true));
                assert(!recovery_prefix_matches(prior, compare, prior.len() as int));
            }
            return false;
        }
        index += 1;
    }
    true
}

/// Rule — The limit is checked before any archived record. Validate every
/// reached row in stored order and report the exact original field error.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires recovery_archive_answers(attempts, validate),
    ensures recovery_archive_result(attempts, validate, result),
))]
pub fn validate_recovery_archive<'a, T, F>(
    attempts: &'a [T],
    validate: F,
) -> Result<(), SandboxModelError>
where
    F: Fn(usize, &'a T) -> bool,
{
    if attempts.len() > 64 {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.work.worktree_recoveries",
        });
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= attempts.len() <= 64,
        recovery_archive_answers(attempts, validate),
        recovery_archive_prefix(attempts, validate, index),
        decreases attempts.len() - index,
    ))]
    while index < attempts.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(validate.requires((index, &attempts@[index as int])));
        }
        if !validate(index, &attempts[index]) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(validate.ensures((index, &attempts@[index as int]), false));
                assert(!validate.ensures((index, &attempts@[index as int]), true));
                assert(!recovery_archive_prefix(attempts, validate, attempts.len()));
            }
            return Err(SandboxModelError::InvalidValue {
                field: "agent.work.worktree_recoveries",
            });
        }
        index += 1;
    }
    Ok(())
}
