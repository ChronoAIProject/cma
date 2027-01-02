use cma_operation_runner::fenced_timeout::{
    create_workspace_claim_transaction::WorkspaceClaimStage, create_workspace_parent_read::*,
};
use cma_sandbox_domain::lease::MajorOpKind;

#[test]
fn parent_read_preserves_error_and_signed_revision_priority() {
    assert!(matches!(
        workspace_claim_parent_read::<u64, u64>(Err(19), u64::MAX),
        WorkspaceClaimParentRead::Unavailable(19)
    ));
    assert!(matches!(
        workspace_claim_parent_read::<u64, u64>(Ok(Some(7)), u64::MAX),
        WorkspaceClaimParentRead::Found(7)
    ));
    assert!(
        matches!(workspace_claim_parent_read::<u64,u64>(Ok(None),i64::MAX as u64),WorkspaceClaimParentRead::ReadChild(revision) if revision==i64::MAX)
    );
    assert!(matches!(
        workspace_claim_parent_read::<u64, u64>(Ok(None), i64::MAX as u64 + 1),
        WorkspaceClaimParentRead::RevisionCorrupt
    ));
}

#[test]
fn orphan_child_preserves_error_and_decodes_only_present_kind() {
    assert!(matches!(
        workspace_orphan_child_read::<u64, MajorOpKind, u64>(Err(31), None),
        WorkspaceOrphanChildRead::Unavailable(31)
    ));
    assert!(matches!(
        workspace_orphan_child_read::<u64, MajorOpKind, u64>(
            Ok(None),
            Some(MajorOpKind::CreateWorkspace)
        ),
        WorkspaceOrphanChildRead::Declined
    ));
    assert!(matches!(
        workspace_orphan_child_read::<u64, MajorOpKind, u64>(Ok(Some(17)), None),
        WorkspaceOrphanChildRead::Declined
    ));
    for kind in [MajorOpKind::CreateWorkspace, MajorOpKind::RemoveWorkspace] {
        assert!(
            matches!(workspace_orphan_child_read::<u64,MajorOpKind,u64>(Ok(Some(17)),Some(kind)),WorkspaceOrphanChildRead::Decode { child:17, kind: selected } if selected==kind)
        );
    }
}

#[test]
fn orphan_decode_retains_optional_lease_and_corrupt_error() {
    assert!(matches!(
        workspace_orphan_lease::<u64, u64, u64>(Ok(None)),
        Ok(WorkspaceClaimStage::ParentMissing(None))
    ));
    assert!(matches!(
        workspace_orphan_lease::<u64, u64, u64>(Ok(Some(13))),
        Ok(WorkspaceClaimStage::ParentMissing(Some(13)))
    ));
    assert!(matches!(
        workspace_orphan_lease::<u64, u64, u64>(Err(39)),
        Err(39)
    ));
}
