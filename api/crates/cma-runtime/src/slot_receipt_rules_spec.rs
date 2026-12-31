use crate::enforcement::{lowercase_hex, matches_at, same_bytes};
use crate::filesystem_rules::path_window;
use vstd::prelude::*;

verus! {
    pub open spec fn slot_home_directory_rule(home_directory: bool, observed_directory: bool, home_device: u64, observed_device: u64, result: bool) -> bool {
        result <==> home_directory && observed_directory && home_device == observed_device
    }

    pub open spec fn slot_observed_inode_rule(expected: u64, observed: Option<u64>, result: bool) -> bool {
        result <==> observed == Some(expected)
    }

    pub open spec fn owned_slot_path_rule(expected: Option<u64>, observed: Option<u64>, result: OwnedSlotPath) -> bool {
        &&& (result == OwnedSlotPath::Absent <==> observed.is_none())
        &&& (result == OwnedSlotPath::Capture <==> observed.is_some() && observed == expected)
        &&& (result == OwnedSlotPath::Refuse <==> observed.is_some() && observed != expected)
    }

    pub open spec fn initial_slot_adoption_rule(current_home: bool, populated: bool, saved: (&[u8], &[u8]), requested: (&[u8], &[u8]), result: bool) -> bool {
        result <==> !current_home && populated && same_bytes(saved.0@, requested.0@)
            && same_bytes(saved.1@, requested.1@)
    }

    pub open spec fn slot_receipt_file_rule(regular: bool, links: u64, size: u64, result: bool) -> bool {
        result <==> regular && links == 1 && size <= 16384
    }

    pub open spec fn slot_receipt_size_rule(size: u64, result: bool) -> bool {
        result <==> size <= 16384
    }

    pub open spec fn slot_receipt_owner_rule(stored: Seq<u8>, requested: Seq<u8>, result: bool) -> bool {
        result <==> same_bytes(stored, requested)
    }

    pub open spec fn pending_slot_receipt_rule(observed: Option<(bool, u64)>, result: PendingReceipt) -> bool {
        &&& (result == PendingReceipt::Create <==> observed.is_none())
        &&& (result == PendingReceipt::RemoveThenCreate <==> observed == Some((true, 1)))
        &&& (result == PendingReceipt::Refuse <==> observed.is_some() && observed != Some((true, 1)))
    }

    pub open spec fn slot_worktree_operation_rule(branch: Option<&[u8]>, prefix: Seq<u8>, result: SlotOperation) -> bool {
        let valid = branch.is_some()
            && branch.unwrap()@.len() == prefix.len() + 64
            && matches_at(branch.unwrap()@, prefix, 0)
            && lowercase_hex(branch.unwrap()@.skip(prefix.len() as int), 64);
        &&& (result == SlotOperation::UseRetainedOperation <==> branch.is_none())
        &&& (result is UseBranchSuffix <==> valid)
        &&& match result {
            SlotOperation::UseBranchSuffix(start) => start == prefix.len(),
            _ => true,
        }
        &&& (result == SlotOperation::Refuse <==> branch.is_some() && !valid)
    }

    pub open spec fn slot_branch_base_rule(observed: Seq<u8>, expected: Seq<u8>, result: bool) -> bool {
        result <==> same_bytes(observed, expected)
    }

    pub open spec fn slot_stage_attempt_rule(attempt: u32, result: Option<u32>) -> bool {
        &&& (result.is_none() <==> attempt == 0)
        &&& (result.is_some() ==> result.unwrap() == attempt)
    }
    pub open spec fn same_slot_lineage_field(left: SlotLineageField, right: SlotLineageField) -> bool {
        use SlotLineageField::*;
        match (left, right) {
            (Absent, Absent) | (Present, Present) => true,
            (Text(left), Text(right)) => same_bytes(left@, right@),
            (Number(left), Number(right)) => left == right,
            (Flag(left), Flag(right)) => left == right,
            (Directory(left_device, left_inode), Directory(right_device, right_inode)) =>
                (left_device, left_inode) == (right_device, right_inode),
            (Path(left), Path(right)) =>
                left@.len() == right@.len() && path_window(left@, 0, right@, 0, left@.len() as int),
            _ => false,
        }
    }

    pub open spec fn slot_lineage_field_rule(left: SlotLineageField, right: SlotLineageField, result: bool) -> bool {
        result <==> same_slot_lineage_field(left, right)
    }

    pub open spec fn slot_lineage_rule(left: Seq<SlotLineageField>, right: Seq<SlotLineageField>, result: bool) -> bool {
        result <==> left.len() == right.len()
            && (forall |i: int| 0 <= i < left.len() ==> same_slot_lineage_field(#[trigger] left[i], right[i]))
    }
    pub open spec fn slot_capture_identity_rule(admitted: (u64, u64), captured: (u64, u64), result: bool) -> bool {
        result <==> admitted == captured
    }
}
