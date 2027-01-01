use vstd::string::StringSliceAdditionalSpecFns;
use crate::lease::{lease_facts, removal_parts_result, valid_removal_rule};
use crate::status::agent_live;
use crate::worktree::naming::{number_value, only_digits};

verus! {

pub open spec fn decimal_value(digits: Seq<u8>) -> Option<u64> {
    let end = digits.len() as int;
    if end > 0 && only_digits(digits, 0, end) && number_value(digits, 0, end) <= u64::MAX {
        Some(number_value(digits, 0, end) as u64)
    } else {
        None
    }
}

pub open spec fn decimal_number_rule(digits: Seq<u8>, number: Option<u64>) -> bool {
    number == decimal_value(digits)
}

pub open spec fn bytes_after(bytes: Seq<u8>, prefix: Seq<u8>) -> Option<Seq<u8>> {
    if prefix.is_prefix_of(bytes) { Some(bytes.skip(prefix.len() as int)) } else { None }
}

/// The part of an operation name behind `workspace:<id>:`.
pub open spec fn workspace_operation_step(operation: Seq<u8>, workspace: Seq<u8>) -> Option<Seq<u8>> {
    match bytes_after(operation, "workspace:".spec_bytes()) {
        Some(named) => match bytes_after(named, workspace) {
            Some(ended) => bytes_after(ended, ":".spec_bytes()),
            None => None,
        },
        None => None,
    }
}

pub open spec fn unsigned_number(digits: Seq<u8>) -> Option<u64> {
    if digits.len() > 0 && digits[0] != b'0' { decimal_value(digits) } else { None }
}

/// The removal that the part behind the Workspace ID stands for.
pub open spec fn step_removal(step: Seq<u8>) -> Option<RemovalIdentity> {
    match bytes_after(step, "remove:".spec_bytes()) {
        Some(digits) => match unsigned_number(digits) {
            Some(revision) => Some(RemovalIdentity::Revision(revision)),
            None => None,
        },
        None => match bytes_after(step, "remove-after:".spec_bytes()) {
            Some(digits) => match unsigned_number(digits) {
                Some(fence) => Some(RemovalIdentity::PredecessorFence(fence)),
                None => None,
            },
            None => None,
        },
    }
}

/// The removal that an operation name stands for in this Workspace.
pub open spec fn named_removal(operation: Seq<u8>, workspace: Seq<u8>) -> Option<RemovalIdentity> {
    match workspace_operation_step(operation, workspace) {
        Some(step) => step_removal(step),
        None => None,
    }
}

pub open spec fn removal_operation_rule(operation: &str, workspace: &str, identity: Option<RemovalIdentity>) -> bool {
    identity == named_removal(operation.spec_bytes(), workspace.spec_bytes())
}

pub open spec fn workspace_removal_rule(
    status: WorkspaceStatus, revision: u64, lease: &ActiveOpLease, workspace: &str, admitted: bool,
) -> bool {
    let identity = named_removal(vstd::utf8::encode_utf8(lease_facts(lease).0), workspace.spec_bytes());
    valid_removal_rule(status, revision, lease, identity, admitted)
}

pub open spec fn removal_child_rule(parent: SandboxStatus, child: AgentStatus, action: Option<MajorOpKind>) -> bool {
    action == match parent {
        SandboxStatus::Paused => if child is Deleted { None } else { Some(MajorOpKind::DeleteAgent) },
        SandboxStatus::Active => if child is Stopped || child is Failed {
            Some(MajorOpKind::DeleteAgent)
        } else if agent_live(child, true) {
            Some(MajorOpKind::StopAgent)
        } else {
            None
        },
        _ => None,
    }
}

} // verus!
