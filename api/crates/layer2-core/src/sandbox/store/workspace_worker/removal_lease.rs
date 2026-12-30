use crate::sandbox::lifecycle::ActiveOpLease;
use crate::sandbox::Workspace;
use cma_sandbox_domain::lease::{removal_parts, valid_removal, RemovalIdentity};

impl Workspace {
    /// Qualify the numbered admission before publishing Workspace removal.
    // formal: blocked — Rust formatting and decimal parsing decode the removal identity. | workspace_removal_lease_binds_the_workspace_and_original_fence
    pub fn has_valid_removal_lease(&self, lease: &ActiveOpLease) -> bool {
        valid_removal(
            self.status,
            self.revision,
            lease,
            removal_identity(&format!("workspace:{}:", self.id), &lease.op_id),
        )
    }

    // formal: no decision — Format the Workspace ID and the predecessor's write fence.
    pub fn removal_successor_id(&self, previous: &ActiveOpLease) -> String {
        format!("workspace:{}:remove-after:{}", self.id, previous.op_fence)
    }
}

// formal: blocked — The string codec parses only the two existing Workspace operation ID spellings. | workspace_removal_lease_binds_the_workspace_and_original_fence
fn removal_identity(prefix: &str, operation_id: &str) -> Option<RemovalIdentity> {
    let (kind, suffix) = operation_id.strip_prefix(prefix)?.split_once(':')?;
    removal_parts(kind, suffix.as_bytes(), suffix.parse::<u64>().ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::WorkspaceProfileRef;
    use crate::sandbox::lifecycle::MajorOpKind;
    use crate::sandbox::lifecycle_test_support::{sandbox, NOW};
    use crate::sandbox::store::workspace_worker::admit_workspace_effect;
    use crate::sandbox::store::workspace_worker::tests::workspace;
    use crate::sandbox::WorkspaceStatus;
    use crate::WorkspaceProfileId;
    use cma_operation_runner::writer::{
        plan_removal, ClaimRequest, LeasePlan, ObservedCustody, RemovalSnapshot,
    };

    fn plan(
        workspace: &Workspace,
        lease: &ActiveOpLease,
        holder: &str,
        now_ms: i64,
        target_present: bool,
    ) -> LeasePlan {
        plan_removal(
            RemovalSnapshot {
                workspace_status: workspace.status,
                lease,
                custody: ObservedCustody::Memory,
                target_present,
                valid_removal: workspace.has_valid_removal_lease(lease),
                successor_id: workspace.removal_successor_id(lease),
            },
            ClaimRequest {
                holder: holder.to_owned(),
                now_ms,
            },
        )
    }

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

        assert!(matches!(
            plan(
                &workspace,
                &incumbent,
                "replacement",
                incumbent.deadline_at_ms - 1,
                false
            ),
            LeasePlan::Replace(_)
        ));
        assert!(matches!(
            plan(
                &workspace,
                &incumbent,
                "replacement",
                incumbent.deadline_at_ms,
                true
            ),
            LeasePlan::Replace(_)
        ));
        assert!(matches!(
            plan(&workspace, &incumbent, "", incumbent.deadline_at_ms, false),
            LeasePlan::Decline | LeasePlan::Conflict
        ));
        let LeasePlan::Restart(restarted) = plan(
            &workspace,
            &incumbent,
            "replacement",
            incumbent.deadline_at_ms,
            false,
        ) else {
            panic!("unpinned removal must restart at the deadline");
        };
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
        assert!(matches!(
            plan(&workspace, &incumbent, "replacement", i64::MAX, false),
            LeasePlan::Conflict
        ));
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
        let original = admit_workspace_effect(None, &workspace, MajorOpKind::RemoveWorkspace, 0)
            .unwrap()
            .lease;
        assert!(workspace.has_valid_removal_lease(&original));

        workspace.revision += 1;
        let taken = original.take_over("fixture-worker".into(), 1).unwrap();
        assert!(workspace.has_valid_removal_lease(&taken));
        let LeasePlan::Restart(successor) = plan(
            &workspace,
            &taken,
            "fixture-successor",
            taken.deadline_at_ms,
            false,
        ) else {
            panic!("valid unpinned takeover must restart at its deadline");
        };
        assert!(workspace.has_valid_removal_lease(&successor));
        let replacement = successor
            .take_over("fixture-replacement".into(), successor.lease_until_ms)
            .unwrap();
        assert!(workspace.has_valid_removal_lease(&replacement));

        let mut foreign = original;
        foreign.op_id = format!("workspace:wks_other:remove:{}", workspace.revision - 1);
        assert!(!workspace.has_valid_removal_lease(&foreign));
        let LeasePlan::Replace(kept) = plan(
            &workspace,
            &foreign,
            "fixture-successor",
            foreign.deadline_at_ms,
            false,
        ) else {
            panic!("foreign removal identity must never produce a restart");
        };
        assert_eq!(kept.op_id, foreign.op_id);
        assert_eq!(kept.originating_fence(), foreign.originating_fence());

        let mut wrong_predecessor = replacement;
        wrong_predecessor.op_id = format!(
            "workspace:{}:remove-after:{}",
            workspace.id,
            taken.originating_fence()
        );
        assert!(!workspace.has_valid_removal_lease(&wrong_predecessor));
    }
}
