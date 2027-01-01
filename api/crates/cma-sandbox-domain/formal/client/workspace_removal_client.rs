use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease, MajorOpKind, RemovalIdentity};
use cma_sandbox_domain::status::*;
use cma_sandbox_domain::workspace::removal::*;
use cma_sandbox_domain::worktree::naming::{number_value, only_digits};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub fn check_decimal_number(digits: &[u8], signed: &[u8], none: &[u8])
    requires digits@ =~= seq![b'0', b'4', b'2'], signed@ =~= seq![b'+', b'4'], none@.len() == 0,
{
    let number = decimal_number(digits);
    let sign = decimal_number(signed);
    let empty = decimal_number(none);
    proof {
        reveal_with_fuel(number_value, 4);
        assert(!(b'0' <= signed@[0] <= b'9'));
    }
    let ghost exact = number == Some(42u64) && sign is None && empty is None;
    assert(exact); // checks decimal_number_rule with workspace_removal_client::check_decimal_number in workspace_removal::a_number_has_only_digits
}

pub fn check_removal_operation(operation: &str, after_fence: &str, padded: &str, foreign: &str, workspace: &str)
    requires
        operation.spec_bytes() =~= "workspace:".spec_bytes() + workspace.spec_bytes() + ":".spec_bytes() + "remove:".spec_bytes() + seq![b'7'],
        workspace_operation_step(after_fence.spec_bytes(), workspace.spec_bytes()) == Some("remove-after:".spec_bytes() + seq![b'7']),
        workspace_operation_step(padded.spec_bytes(), workspace.spec_bytes()) == Some("remove:".spec_bytes() + seq![b'0', b'7']),
        workspace_operation_step(foreign.spec_bytes(), workspace.spec_bytes()) is None,
{
    let revision = removal_operation(operation, workspace);
    let fence = removal_operation(after_fence, workspace);
    let zero = removal_operation(padded, workspace);
    let other = removal_operation(foreign, workspace);
    proof { removal_steps(operation.spec_bytes(), workspace.spec_bytes()); }
    let ghost exact = revision == Some(RemovalIdentity::Revision(7)) && fence == Some(RemovalIdentity::PredecessorFence(7))
        && zero is None && other is None;
    assert(exact); // checks removal_operation_rule with workspace_removal_client::check_removal_operation in workspace_removal::a_removal_is_named_after_its_workspace
}

/// The parts of `workspace:<id>:remove:7`, and why `remove-after:` is not read as `remove:`.
proof fn removal_steps(operation: Seq<u8>, workspace: Seq<u8>)
    requires operation =~= "workspace:".spec_bytes() + workspace + ":".spec_bytes() + "remove:".spec_bytes() + seq![b'7'],
    ensures
        workspace_operation_step(operation, workspace) == Some("remove:".spec_bytes() + seq![b'7']),
        bytes_after("remove:".spec_bytes() + seq![b'7'], "remove:".spec_bytes()) == Some(seq![b'7']),
        bytes_after("remove:".spec_bytes() + seq![b'0', b'7'], "remove:".spec_bytes()) == Some(seq![b'0', b'7']),
        bytes_after("remove-after:".spec_bytes() + seq![b'7'], "remove:".spec_bytes()) is None,
        bytes_after("remove-after:".spec_bytes() + seq![b'7'], "remove-after:".spec_bytes()) == Some(seq![b'7']),
        unsigned_number(seq![b'7']) == Some(7u64), unsigned_number(seq![b'0', b'7']) is None,
{
    let kind = "workspace:".spec_bytes(); let colon = ":".spec_bytes(); let remove = "remove:".spec_bytes(); let after = "remove-after:".spec_bytes();
    reveal_strlit("remove:"); reveal_strlit("remove-after:");
    vstd::string::is_ascii_spec_bytes("remove:"); vstd::string::is_ascii_spec_bytes("remove-after:");
    let step = remove + seq![b'7'];
    assert(operation.take(kind.len() as int) =~= kind);
    let named = operation.skip(kind.len() as int);
    assert(named =~= workspace + colon + step);
    assert(named.take(workspace.len() as int) =~= workspace);
    let ended = named.skip(workspace.len() as int);
    assert(ended =~= colon + step);
    assert(ended.take(colon.len() as int) =~= colon);
    assert(ended.skip(colon.len() as int) =~= step);
    assert(step.take(remove.len() as int) =~= remove && step.skip(remove.len() as int) =~= seq![b'7']);
    let zero = remove + seq![b'0', b'7'];
    assert(zero.take(remove.len() as int) =~= remove && zero.skip(remove.len() as int) =~= seq![b'0', b'7']);
    let fence = after + seq![b'7'];
    assert(fence.take(after.len() as int) =~= after && fence.skip(after.len() as int) =~= seq![b'7']);
    assert(fence[6] == after[6] && after[6] != remove[6]);
    assert(!remove.is_prefix_of(fence)) by { if remove.is_prefix_of(fence) { assert(fence.take(remove.len() as int)[6] == remove[6]); } }
    reveal_with_fuel(number_value, 3);
}

pub fn check_workspace_removal(lease: &ActiveOpLease, workspace: &str)
    requires
        named_removal(encode_utf8(lease_facts(lease).0), workspace.spec_bytes()) == Some(RemovalIdentity::Revision(7)),
        lease_facts(lease).1 is RemoveWorkspace, lease_facts(lease).2 == 3, lease_facts(lease).3 is None, lease_facts(lease).4.len() > 0,
{
    let same = removal_admitted(WorkspaceStatus::Removing, 7, lease, workspace);
    let early = removal_admitted(WorkspaceStatus::Removing, 6, lease, workspace);
    let ready = removal_admitted(WorkspaceStatus::Ready, 7, lease, workspace);
    let ghost exact = same && !early && !ready;
    assert(exact); // checks workspace_removal_rule with workspace_removal_client::check_workspace_removal in workspace_removal::a_lease_removes_only_its_own_workspace
}

pub fn check_removal_child() {
    let deleting = removal_child_action(SandboxStatus::Paused, AgentStatus::Deleting);
    let deleted = removal_child_action(SandboxStatus::Paused, AgentStatus::Deleted);
    let live = removal_child_action(SandboxStatus::Active, AgentStatus::Working);
    let ended = removal_child_action(SandboxStatus::Active, AgentStatus::Failed);
    let stopping = removal_child_action(SandboxStatus::Active, AgentStatus::Stopping);
    let elsewhere = removal_child_action(SandboxStatus::Pausing, AgentStatus::Stopped);
    let ghost exact = deleting == Some(MajorOpKind::DeleteAgent) && deleted is None && live == Some(MajorOpKind::StopAgent)
        && ended == Some(MajorOpKind::DeleteAgent) && stopping is None && elsewhere is None;
    assert(exact); // checks removal_child_rule with workspace_removal_client::check_removal_child in workspace_removal::a_removal_asks_each_agent_for_its_next_step
}

} // verus!
