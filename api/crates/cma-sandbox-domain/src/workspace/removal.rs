//! Which stored operation removes a Workspace, and what the removal asks of its Agents.
use crate::admission::{classify_request, AdmissionDecision, AdmissionRequest, AdmissionState};
use crate::lease::{removal_parts, valid_removal, ActiveOpLease, MajorOpKind, RemovalIdentity};
use crate::status::{AgentStatus, SandboxStatus, WorkspaceStatus};
use crate::worktree::record::after;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("removal_spec.rs");

// Rule — A number has only ASCII digits, at least one, and fits in 64 bits.
#[cfg_attr(verus_keep_ghost, verus_spec(number => ensures decimal_number_rule(digits@, number)))]
pub fn decimal_number(digits: &[u8]) -> Option<u64> {
    if digits.is_empty() {
        return None;
    }
    let mut index = 0;
    let mut value = 0u64;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            digits@.len() > 0,
            index <= digits.len(),
            only_digits(digits@, 0, index as int),
            value as int == number_value(digits@, 0, index as int),
        decreases digits.len() - index,
    ))]
    while index < digits.len() {
        let byte = digits[index];
        if !byte.is_ascii_digit() {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(!only_digits(digits@, 0, digits@.len() as int)); }
            return None;
        }
        let digit = (byte - b'0') as u64;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal_with_fuel(number_value, 2);
            assert(only_digits(digits@, 0, index as int + 1));
        }
        if value > (u64::MAX - digit) / 10 {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn value_never_falls(name: Seq<u8>, part: int, end: int)
                    requires 0 <= part <= end <= name.len(), only_digits(name, 0, end),
                    ensures 0 <= number_value(name, 0, part) <= number_value(name, 0, end),
                    decreases end,
                {
                    reveal_with_fuel(number_value, 2);
                    if 0 < end {
                        assert(b'0' <= name[end - 1] <= b'9');
                        value_never_falls(name, if part < end { part } else { end - 1 }, end - 1);
                    }
                }
                if only_digits(digits@, 0, digits@.len() as int) {
                    value_never_falls(digits@, index as int + 1, digits@.len() as int);
                }
            }
            return None;
        }
        value = 10 * value + digit;
        index += 1;
    }
    Some(value)
}

// Rule — The operation is named `workspace:<id>:remove:<revision>` or `workspace:<id>:remove-after:<fence>`, with a number without a sign or a leading zero.
#[cfg_attr(verus_keep_ghost, verus_spec(identity => ensures removal_operation_rule(operation, workspace, identity)))]
pub fn removal_operation(operation: &str, workspace: &str) -> Option<RemovalIdentity> {
    let named = after(operation.as_bytes(), "workspace:".as_bytes())?;
    let ended = after(named, workspace.as_bytes())?;
    removal_step(after(ended, ":".as_bytes())?)
}

/// The removal behind the Workspace ID, read from its tag and its number.
#[cfg_attr(verus_keep_ghost, verus_spec(identity => ensures identity == step_removal(step@)))]
fn removal_step(step: &[u8]) -> Option<RemovalIdentity> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("remove");
        reveal_strlit("remove-after");
        assert("remove"@.len() != "remove-after"@.len());
    }
    if let Some(digits) = after(step, "remove:".as_bytes()) {
        return numbered_removal("remove", digits);
    }
    numbered_removal("remove-after", after(step, "remove-after:".as_bytes())?)
}

/// The removal of one tag with an unsigned number.
#[cfg_attr(verus_keep_ghost, verus_spec(identity => ensures
    removal_parts_result(tag, digits, unsigned_number(digits@), identity)))]
fn numbered_removal(tag: &str, digits: &[u8]) -> Option<RemovalIdentity> {
    let number = decimal_number(digits);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        if digits@.len() > 0 && digits@[0] == b'+' {
            assert(!(b'0' <= digits@[0] <= b'9'));
            assert(!only_digits(digits@, 0, digits@.len() as int));
        }
    }
    removal_parts(tag, digits, number)
}

// Rule — A lease removes a Workspace when its operation is named after this Workspace and fits the stored status, revision and fences.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures workspace_removal_rule(status, revision, lease, workspace, admitted)))]
pub fn removal_admitted(
    status: WorkspaceStatus,
    revision: u64,
    lease: &ActiveOpLease,
    workspace: &str,
) -> bool {
    let identity = removal_operation(lease.observe().id, workspace);
    valid_removal(status, revision, lease, identity)
}

// Rule — Below a paused Sandbox every Agent that is not deleted is deleted. Below an active one a stopped or failed Agent is deleted, and a live one is stopped first. Nothing is asked in any other case.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures removal_child_rule(parent, child, action)))]
pub fn removal_child_action(parent: SandboxStatus, child: AgentStatus) -> Option<MajorOpKind> {
    let (requested, kind) = match (parent, child) {
        (SandboxStatus::Paused, AgentStatus::Deleting) => return Some(MajorOpKind::DeleteAgent),
        (SandboxStatus::Paused, AgentStatus::Deleted) => return None,
        (SandboxStatus::Paused, _)
        | (SandboxStatus::Active, AgentStatus::Stopped | AgentStatus::Failed) => (
            AdmissionRequest::DeleteAgent(child),
            MajorOpKind::DeleteAgent,
        ),
        // The Removing Workspace owns this Stop even if the child
        // was already paused by an earlier parent operation.
        (SandboxStatus::Active, AgentStatus::Paused) => return Some(MajorOpKind::StopAgent),
        (SandboxStatus::Active, _) if child.is_live() => {
            (AdmissionRequest::StopAgent(child), MajorOpKind::StopAgent)
        }
        _ => return None,
    };
    let state = AdmissionState {
        sandbox: parent,
        in_flight_update_target: None,
        has_working_agent: false,
    };
    match classify_request(state, requested) {
        AdmissionDecision::Admit | AdmissionDecision::Preempt => Some(kind),
        _ => None,
    }
}
