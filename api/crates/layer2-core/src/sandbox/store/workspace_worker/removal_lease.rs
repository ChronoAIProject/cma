use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use crate::sandbox::Workspace;
use cma_sandbox_domain::lease::{valid_removal, RemovalIdentity};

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

    /// Replace an expired removal whose effect never acquired a runtime target.
    /// Callers must prove absence of the target under the same write fence.
    pub fn restart_undispatched_removal(
        &self,
        previous: &ActiveOpLease,
        holder: &str,
        now_ms: i64,
    ) -> Option<ActiveOpLease> {
        if !self.has_valid_removal_lease(previous) || previous.deadline_at_ms > now_ms {
            return None;
        }
        ActiveOpLease::successor(
            Some(previous),
            self.removal_successor_id(previous),
            MajorOpKind::RemoveWorkspace,
            holder.to_owned(),
            now_ms,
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
    if suffix.starts_with('0') || suffix.starts_with('+') {
        return None;
    }
    let number = suffix.parse::<u64>().ok()?;
    match kind {
        "remove" => Some(RemovalIdentity::Revision(number)),
        "remove-after" => Some(RemovalIdentity::PredecessorFence(number)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::WorkspaceProfileRef;
    use crate::sandbox::lifecycle_test_support::{sandbox, NOW};
    use crate::sandbox::store::workspace_worker::tests::workspace;
    use crate::sandbox::store::WorkspaceEffectState;
    use crate::sandbox::WorkspaceStatus;
    use crate::WorkspaceProfileId;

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
