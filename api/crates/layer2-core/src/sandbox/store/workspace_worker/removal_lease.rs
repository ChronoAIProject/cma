use cma_sandbox_domain::removal::{removal_restart_due, valid_removal_lease, RemovalLease};

use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use crate::sandbox::{Workspace, WorkspaceStatus};

impl Workspace {
    // formal: blocked — The legacy Workspace aggregate and lease accessors have no verified imports. | removal_restart_preserves_canonical_identity_and_cutoff
    fn removal_lease_facts<'a>(&'a self, lease: &'a ActiveOpLease) -> RemovalLease<'a> {
        RemovalLease {
            removing: self.status == WorkspaceStatus::Removing,
            remove_kind: lease.op_kind == MajorOpKind::RemoveWorkspace,
            workspace_id: self.id.as_str(),
            revision: self.revision,
            operation_id: &lease.op_id,
            holder: &lease.owner_member,
            authority_fence: lease.op_fence,
            originating_fence: lease.originating_fence(),
        }
    }

    /// Qualify the numbered admission before publishing Workspace removal.
    // formal: blocked — The legacy Workspace aggregate supplies the removal identity fields. | removal_restart_preserves_canonical_identity_and_cutoff
    pub fn has_valid_removal_lease(&self, lease: &ActiveOpLease) -> bool {
        valid_removal_lease(self.removal_lease_facts(lease))
    }

    /// Replace an expired removal whose effect never acquired a runtime target.
    /// Callers must prove absence of the target under the same write fence.
    // formal: blocked — The legacy lease constructor and formatted successor ID stay with the lifecycle aggregate. | removal_restart_preserves_canonical_identity_and_cutoff
    pub fn restart_undispatched_removal(
        &self,
        previous: &ActiveOpLease,
        holder: &str,
        now_ms: i64,
    ) -> Option<ActiveOpLease> {
        if !removal_restart_due(
            self.removal_lease_facts(previous),
            previous.deadline_at_ms,
            now_ms,
        ) {
            return None;
        }
        ActiveOpLease::successor(
            Some(previous),
            format!("workspace:{}:remove-after:{}", self.id, previous.op_fence),
            MajorOpKind::RemoveWorkspace,
            holder.to_owned(),
            now_ms,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::WorkspaceProfileRef;
    use crate::sandbox::lifecycle_test_support::{sandbox, NOW};
    use crate::sandbox::store::workspace_worker::tests::workspace;
    use crate::sandbox::store::WorkspaceEffectState;
    use crate::WorkspaceProfileId;

    #[test]
    fn removal_restart_preserves_canonical_identity_and_cutoff() {
        let mut workspace = workspace(
            &sandbox(),
            WorkspaceProfileRef {
                id: WorkspaceProfileId("wkp_removal_restart".into()),
                revision: 1,
            },
        );
        workspace
            .transition(WorkspaceStatus::Removing, NOW.into(), None)
            .unwrap();
        workspace.revision = 8;
        let mut incumbent = ActiveOpLease::successor(
            None,
            format!("workspace:{}:remove:8", workspace.id),
            MajorOpKind::RemoveWorkspace,
            "fixture-incumbent".into(),
            0,
        )
        .unwrap();
        assert!(workspace.has_valid_removal_lease(&incumbent));
        for invalid in ["0", "08", "+8", "9", "18446744073709551616"] {
            incumbent.op_id = format!("workspace:{}:remove:{invalid}", workspace.id);
            assert!(!workspace.has_valid_removal_lease(&incumbent), "{invalid}");
        }
        incumbent.op_id = format!("workspace:{}:remove:8", workspace.id);

        assert!(workspace
            .restart_undispatched_removal(&incumbent, "replacement", incumbent.deadline_at_ms - 1)
            .is_none());
        assert!(workspace
            .restart_undispatched_removal(&incumbent, "", incumbent.deadline_at_ms)
            .is_none());
        let restarted = workspace
            .restart_undispatched_removal(&incumbent, "replacement", incumbent.deadline_at_ms)
            .unwrap();
        assert_eq!(
            restarted.op_id,
            format!("workspace:{}:remove-after:1", workspace.id)
        );
        assert_eq!(restarted.originating_fence(), 2);
        assert_eq!(restarted.op_fence, 2);
        assert_eq!(restarted.owner_member, "replacement");
        assert_eq!(restarted.lease_until_ms, incumbent.deadline_at_ms + 5_000);
        assert_eq!(restarted.deadline_at_ms, incumbent.deadline_at_ms + 180_000);
        assert!(workspace.has_valid_removal_lease(&restarted));
        assert!(workspace
            .restart_undispatched_removal(&incumbent, "replacement", i64::MAX)
            .is_none());
    }

    #[test]
    fn workspace_removal_lease_binds_the_workspace_and_original_fence() {
        let mut workspace = workspace(
            &sandbox(),
            WorkspaceProfileRef {
                id: WorkspaceProfileId("wkp_removal_lease".into()),
                revision: 1,
            },
        );
        workspace
            .transition(WorkspaceStatus::Removing, NOW.into(), None)
            .unwrap();
        let original =
            WorkspaceEffectState::admitted(None, &workspace, MajorOpKind::RemoveWorkspace, 0)
                .unwrap()
                .lease;
        assert!(workspace.has_valid_removal_lease(&original));

        workspace.revision += 1;
        let taken = original.take_over("fixture-worker".into(), 1).unwrap();
        assert!(workspace.has_valid_removal_lease(&taken));
        let successor = workspace
            .restart_undispatched_removal(&taken, "fixture-successor", taken.deadline_at_ms)
            .unwrap();
        assert!(workspace.has_valid_removal_lease(&successor));
        let replacement = successor
            .take_over("fixture-replacement".into(), successor.lease_until_ms)
            .unwrap();
        assert!(workspace.has_valid_removal_lease(&replacement));

        let mut foreign = original;
        foreign.op_id = format!("workspace:wks_other:remove:{}", workspace.revision - 1);
        assert!(!workspace.has_valid_removal_lease(&foreign));
        assert!(workspace
            .restart_undispatched_removal(&foreign, "fixture-successor", foreign.deadline_at_ms)
            .is_none());

        let mut wrong_predecessor = replacement;
        wrong_predecessor.op_id = format!(
            "workspace:{}:remove-after:{}",
            workspace.id,
            taken.originating_fence()
        );
        assert!(!workspace.has_valid_removal_lease(&wrong_predecessor));
    }
}
