use cma_runtime::admission::Descendants;
use cma_runtime::indexed_authority::*;

#[test]
fn indexed_authority_boundaries() {
    assert_eq!(slot_identity(Scope::Slot("agent")), Some("agent"));
    assert_eq!(slot_identity(Scope::Workspace), None);
    assert_eq!(pending_read(Scope::Credential, Descendants::Invalidate), PendingRead::Global);
    assert_eq!(pending_read(Scope::Credential, Descendants::Preserve), PendingRead::Skip);
    assert_eq!(target_read(false, false, Scope::Workspace, Descendants::Invalidate), TargetRead::Descendants);
    assert_eq!(target_read(true, false, Scope::Workspace, Descendants::Invalidate), TargetRead::Hold);
    assert_eq!(historical_worktree(Some("tree"), Some("agent"), Some("w")), true);
    assert_eq!(historical_worktree(Some("tree"), Some("agent"), None), false);
    assert_eq!(pending_member(None, Some("w")), true);
    assert_eq!(pending_member(Some("other"), Some("w")), false);
    assert_eq!(authority_bytes(65536, 65536), true);
    assert_eq!(authority_bytes(65537, 65536), false);
    assert_eq!(authority_column(0), (Disposition::Present, None));
    assert_eq!(authority_column(1), (Disposition::Absent, Some(0)));
    assert_eq!(absence_bounds(Some(4), Some(4)), true);
    assert_eq!(absence_bounds(Some(4), None), false);
    let matching = [4u64, 7];
    let newer = [7u64, 8];
    assert_eq!(high_water(&matching, 7), true);
    assert_eq!(high_water(&newer, 7), false);
    assert_eq!(creates_authority(0), true);
    assert_eq!(creates_authority(1), false);
    assert_eq!(row_lineage(7, Disposition::Absent, Disposition::Absent, 11, 11), true);
    assert_eq!(row_lineage(7, Disposition::Absent, Disposition::Absent, 11, 12), false);
    assert_eq!(endpoint_replaced(Endpoint::LastAbsent, Disposition::Absent, Some(3), 3), true);
    assert_eq!(endpoint_replaced(Endpoint::FirstAbsent, Disposition::Absent, Some(3), 3), false);
    assert_eq!(resource_matches(Resource::Process("agent", Some(2)), Resource::Process("agent", Some(2))), true);
    assert_eq!(resource_matches(Resource::Process("agent", Some(2)), Resource::Process("agent", None)), false);
    assert_eq!(scope_uses_index(Scope::Slot("agent")), true);
    assert_eq!(scope_uses_index(Scope::Sandbox), false);
    assert_eq!(historical_fence(None), Some(0));
    assert_eq!(historical_fence(Some(&[])), None);
    assert_eq!(historical_fence(Some(&17u64.to_be_bytes())), Some(17));
    assert_eq!(historical_fence(Some(&[0; 8])), None);
    assert!(!high_water(&[], 0));
    assert!(!absence_bounds(Some(5), Some(4)));
    assert!(!resource_matches(Resource::Home("agent"), Resource::Skill("agent", "agent")));
}
