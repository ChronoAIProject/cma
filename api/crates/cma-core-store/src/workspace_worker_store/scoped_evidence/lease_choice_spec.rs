use cma_operation_runner::writer::removal_result as removal_plan_result;
use cma_runtime_wire::agent_process_identity::{
    decimal_bytes_value, unsigned_decimal_representation,
};
use cma_sandbox_domain::lease::{lease_facts, valid_removal_rule};

verus! {

pub open spec fn workspace_creation_read<T>(probe: Probe, operation: Option<T>, read: CreationRead<T>) -> bool {
    match read {
        CreationRead::Start => probe is Start && operation.is_none(),
        CreationRead::Decode(value) => probe is Decode && operation == Some(value),
        CreationRead::Decline => !(probe is Start && operation.is_none())
            && !(probe is Decode && operation.is_some()),
    }
}

pub open spec fn workspace_creation_id(workspace: &str, plan: CreationId) -> bool {
    plan.prefix@ == "workspace:"@ && plan.workspace@ == workspace@ && plan.suffix@ == ":create"@
}

pub open spec fn workspace_creation_result(
    plan: LeasePlan, incumbent: Option<ActiveOpLease>, result: Result<Option<ActiveOpLease>, ()>,
) -> bool {
    result == (match plan {
        LeasePlan::Replace(lease) => Ok(Some(lease)),
        LeasePlan::Resume => if incumbent.is_some() { Ok(incumbent) } else { Err(()) },
        LeasePlan::Decline => Ok(None),
        _ => Err(()),
    })
}

pub open spec fn workspace_removal_result(plan: LeasePlan, outcome: Result<Option<ActiveOpLease>, ()>) -> bool {
    outcome == (match plan {
        LeasePlan::Replace(lease) | LeasePlan::Restart(lease) => Ok(Some(lease)),
        LeasePlan::Decline => Ok(None),
        _ => Err(()),
    })
}

pub open spec fn removal_prefix_matches(raw: Seq<u8>, prefix: Seq<u8>) -> bool {
    prefix.len() <= raw.len() && raw.take(prefix.len() as int) =~= prefix
}

pub open spec fn removal_suffix_rule(raw: Seq<u8>, prefix: Seq<u8>, result: Option<&[u8]>) -> bool {
    match result {
        Some(tail) => removal_prefix_matches(raw, prefix) && tail@ == raw.skip(prefix.len() as int),
        None => !removal_prefix_matches(raw, prefix),
    }
}

pub open spec fn removal_number(digits: Seq<u8>) -> Option<u64> {
    let value = decimal_bytes_value(digits);
    if digits =~= seq![b'1'] {
        Some(1)
    } else if digits.len() > 0 && digits[0] != b'0' && 1 < value <= u64::MAX
        && (forall |i: int| 0 <= i < digits.len() ==> 48 <= #[trigger] digits[i] <= 57)
    {
        Some(value as u64)
    } else {
        None
    }
}

pub open spec fn scoped_removal_identity_rule(
    workspace: &str, operation_id: &str, result: Option<RemovalIdentity>,
) -> bool {
    result == decoded_removal_identity(workspace@, operation_id@)
}

pub open spec fn decoded_removal_identity(workspace: Seq<char>, operation_id: Seq<char>) -> Option<RemovalIdentity> {
    let prefix = vstd::utf8::encode_utf8("workspace:"@ + workspace);
    let raw = vstd::utf8::encode_utf8(operation_id);
    let tail = raw.skip(prefix.len() as int);
    let revision = b":remove:"@;
    let predecessor = b":remove-after:"@;
    if !removal_prefix_matches(raw, prefix) {
        None
    } else if removal_prefix_matches(tail, revision) {
        match removal_number(tail.skip(revision.len() as int)) {
            Some(number) => Some(RemovalIdentity::Revision(number)),
            None => None,
        }
    } else if removal_prefix_matches(tail, predecessor) {
        match removal_number(tail.skip(predecessor.len() as int)) {
            Some(number) => Some(RemovalIdentity::PredecessorFence(number)),
            None => None,
        }
    } else {
        None
    }
}

pub open spec fn scoped_removal_snapshot(
    workspace: &str, status: WorkspaceStatus, revision: u64, lease: &ActiveOpLease,
    custody: ObservedCustody, target_present: bool, snapshot: RemovalSnapshot,
) -> bool {
    let observed = lease_facts(lease);
    &&& snapshot.workspace_status == status && snapshot.lease == lease
    &&& snapshot.custody == custody && snapshot.target_present == target_present
    &&& snapshot.successor_id@ == "workspace:"@ + workspace@ + ":remove-after:"@
        + unsigned_decimal_representation(observed.2)
    &&& valid_removal_rule(status, revision, lease, decoded_removal_identity(workspace@, observed.0),
        snapshot.valid_removal)
}

pub open spec fn scoped_removal_plan_rule(
    workspace: &str, status: WorkspaceStatus, revision: u64, lease: &ActiveOpLease,
    custody: ObservedCustody, target_present: bool, request: ClaimRequest, result: LeasePlan,
) -> bool {
    exists |snapshot: RemovalSnapshot|
        scoped_removal_snapshot(workspace, status, revision, lease, custody, target_present, snapshot)
        && #[trigger] removal_plan_result(snapshot, request, result)
}

}
