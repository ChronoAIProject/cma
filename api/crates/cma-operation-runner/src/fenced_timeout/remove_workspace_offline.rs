//! Plan retained Workspace removal from the actual home and directory observations.

use super::remove_workspace_identity::{parse_removal_number, removal_suffix};
use cma_sandbox_domain::{
    admission::{classify_request, AdmissionDecision, AdmissionRequest, AdmissionState},
    first_message_shape::FirstMessageDelivery,
    lease::{LeaseObservation, MajorOpKind, OpExecPhase},
    status::{AgentStatus, SandboxStatus},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("remove_workspace_offline_spec.rs");

/// Rule — Retain one nonempty directory component with no separator, dot
/// traversal or Unicode control character.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_directory_segment_result(value, result)))]
pub fn removal_directory_segment(value: &str) -> bool {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("");
        reveal_strlit(".");
        reveal_strlit("..");
        assert(""@ =~= Seq::<char>::empty());
    }
    if value == "" || value == "." || value == ".." {
        return false;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(value@ != ""@ && value@ != "."@ && value@ != ".."@);
        assert(value@.len() != 0) by {
            if value@.len() == 0 {
                assert(value@ =~= ""@);
            }
        }
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(scalars =>
        invariant
            value@.len() != 0 && value@ != "."@ && value@ != ".."@,
            removal_segment_prefix(value@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter)),
        ensures removal_segment_prefix(value@, Seq::empty()),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter).len(),
    ))]
    for scalar in value.chars() {
        if matches!(scalar, '/' | '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}') {
            return false;
        }
    }
    true
}

/// Rule — Retain the root only for the admitted name and its exact Home path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_directory_root_result(home, name, name_valid, observed, result)))]
pub fn removal_directory_root(home: &str, name: &str, name_valid: bool, observed: &str) -> bool {
    let mut expected = home.to_owned();
    expected.push_str(name);
    name_valid && observed == expected.as_str()
}

/// Rule — A Worktree is covered by the root only when its actual path matches
/// the original name with a positive decoded ordinal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_directory_worktree_result(root, name, ordinal, observed, result)))]
pub fn removal_directory_worktree(
    root: &str,
    name: &str,
    ordinal: Option<u64>,
    observed: &str,
) -> bool {
    let mut expected = root.to_owned();
    expected.push_str("/.worktrees/");
    expected.push_str(name);
    matches!(ordinal, Some(number) if number > 0) && observed == expected.as_str()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RemovalHomeError<E> {
    NotReady,
    Corrupt(E),
}

/// Rule — Absence of an attachment waits. A present attachment supplies the
/// exact identity or its original decode error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_home_identity_result(observed, result)))]
pub fn removal_home_identity<I, E>(
    observed: Option<Result<I, E>>,
) -> Result<I, RemovalHomeError<E>> {
    match observed {
        None => Err(RemovalHomeError::NotReady),
        Some(Ok(identity)) => Ok(identity),
        Some(Err(error)) => Err(RemovalHomeError::Corrupt(error)),
    }
}

/// Rule — An already Deleting child or one selected for offline Delete may be settled.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures offline_removal_child_entry_result(status, selected, accepted)))]
pub fn offline_removal_child_entry(status: AgentStatus, selected: Option<MajorOpKind>) -> bool {
    matches!(status, AgentStatus::Deleting) || matches!(selected, Some(MajorOpKind::DeleteAgent))
}

/// Rule — Copy a Stop's reason only from a Stopping Agent with executing custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures offline_removal_stop_reason_result(status, lease, reason, result)))]
pub fn offline_removal_stop_reason<R>(
    status: AgentStatus,
    lease: Option<LeaseObservation<'_>>,
    reason: Option<R>,
) -> Result<Option<R>, ()> {
    if !matches!(status, AgentStatus::Stopping) {
        return Ok(None);
    }
    match (lease, reason) {
        (Some(lease), Some(reason))
            if matches!(lease.kind, MajorOpKind::StopAgent)
                && matches!(lease.phase, OpExecPhase::Executing)
                && lease.fence > 0 =>
        {
            Ok(Some(reason))
        }
        _ => Err(()),
    }
}

/// Rule — Project to Paused only for children whose live execution has already stopped.
#[cfg_attr(verus_keep_ghost, verus_spec(pause => ensures offline_removal_child_pause_result(status, pause)))]
pub fn offline_removal_child_pause(status: AgentStatus) -> bool {
    matches!(
        status,
        AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval
    )
}

/// Rule — Finish the existing numbered Delete only from a Deleting Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures offline_removal_delete_lease_result(status, lease, accepted)))]
pub fn offline_removal_delete_lease(
    status: AgentStatus,
    lease: Option<LeaseObservation<'_>>,
) -> bool {
    matches!(status, AgentStatus::Deleting)
        && matches!(lease, Some(lease)
        if matches!(lease.kind, MajorOpKind::DeleteAgent)
            && matches!(lease.phase, OpExecPhase::Executing)
            && lease.fence > 0)
}

/// Rule — A recorded history tail must be the Agent's exact sequence. No history
/// corresponds to sequence zero.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures offline_removal_history_tail_result(tail, sequence, matches)))]
pub fn offline_removal_history_tail(tail: Option<u64>, sequence: u64) -> bool {
    tail.unwrap_or(0) == sequence
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OfflineRemovalFirstMessage<T> {
    Preserve,
    FailBeforeDispatch(T),
    FailAttempted(T),
}

/// Rule — Preserve absent and terminal first messages. Fail a queued startup
/// differently from a previously attempted delivery.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures offline_removal_first_message_result(message, route)))]
pub fn offline_removal_first_message<T>(
    message: Option<(T, FirstMessageDelivery)>,
) -> OfflineRemovalFirstMessage<T> {
    match message {
        None | Some((_, FirstMessageDelivery::Completed | FirstMessageDelivery::Failed)) => {
            OfflineRemovalFirstMessage::Preserve
        }
        Some((message, FirstMessageDelivery::Queued)) => {
            OfflineRemovalFirstMessage::FailBeforeDispatch(message)
        }
        Some((message, _)) => OfflineRemovalFirstMessage::FailAttempted(message),
    }
}

/// Rule — The Worktree being removed must still name the exact Workspace and Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures offline_removal_worktree_backlink_result(workspace, agent, tree_workspace, backlink, exact)))]
pub fn offline_removal_worktree_backlink(
    workspace: &str,
    agent: &str,
    tree_workspace: &str,
    backlink: Option<&str>,
) -> bool {
    tree_workspace == workspace && matches!(backlink, Some(actual) if actual == agent)
}

/// Rule — Accept the original positive unsigned Worktree ordinal, including a
/// leading ASCII plus or leading zeroes, after only the exact `wt-` prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_worktree_ordinal_result(name, result)))]
pub fn removal_worktree_ordinal(name: &str) -> Option<u64> {
    let suffix = removal_suffix(name.as_bytes(), b"wt-")?;
    let digits = if !suffix.is_empty() && suffix[0] == b'+' {
        &suffix[1..]
    } else {
        suffix
    };
    let mut zeros = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            zeros <= digits.len(),
            forall |index: int| 0 <= index < zeros ==> #[trigger] digits@[index] == b'0',
        decreases digits.len() - zeros,
    ))]
    while zeros < digits.len() && digits[zeros] == b'0' {
        zeros += 1;
    }
    let number = parse_removal_number(&digits[zeros..]);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(removal_zero_prefix(digits@, zeros as int));
        assert(exists |count: int| #[trigger] removal_zero_prefix(digits@, count)
            && number == removal_number(digits@.skip(count)));
    }
    number
}

/// Rule — Reuse the already Deleting child, skip a Deleted child and ask the
/// original Paused Delete admission for every other status.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures paused_removal_child_action_result(status, action)))]
pub fn paused_removal_child_action(status: AgentStatus) -> Option<MajorOpKind> {
    match status {
        AgentStatus::Deleting => return Some(MajorOpKind::DeleteAgent),
        AgentStatus::Deleted => return None,
        _ => {}
    }
    let decision = classify_request(
        AdmissionState {
            sandbox: SandboxStatus::Paused,
            in_flight_update_target: None,
            has_working_agent: false,
        },
        AdmissionRequest::DeleteAgent(status),
    );
    if matches!(decision, AdmissionDecision::Admit | AdmissionDecision::Preempt) {
        Some(MajorOpKind::DeleteAgent)
    } else {
        None
    }
}
