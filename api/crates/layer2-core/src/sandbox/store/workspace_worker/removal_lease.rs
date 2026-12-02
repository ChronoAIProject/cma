use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use crate::sandbox::{Workspace, WorkspaceStatus};

impl Workspace {
    /// Qualify the numbered admission before publishing Workspace removal.
    pub fn has_valid_removal_lease(&self, lease: &ActiveOpLease) -> bool {
        let originating_fence = lease.originating_fence();
        if self.status != WorkspaceStatus::Removing
            || lease.op_kind != MajorOpKind::RemoveWorkspace
            || lease.owner_member.is_empty()
            || !(1..=lease.op_fence).contains(&originating_fence)
        {
            return false;
        }
        let prefix = format!("workspace:{}:", self.id);
        let Some((kind, suffix)) = lease
            .op_id
            .strip_prefix(&prefix)
            .and_then(|operation| operation.split_once(':'))
        else {
            return false;
        };
        if suffix.starts_with('0') || suffix.starts_with('+') {
            return false;
        }
        let Ok(number) = suffix.parse::<u64>() else {
            return false;
        };

        match kind {
            "remove" => number <= self.revision,
            "remove-after" => number.checked_add(1) == Some(originating_fence),
            _ => false,
        }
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
            format!("workspace:{}:remove-after:{}", self.id, previous.op_fence),
            MajorOpKind::RemoveWorkspace,
            holder.to_owned(),
            now_ms,
        )
    }
}
