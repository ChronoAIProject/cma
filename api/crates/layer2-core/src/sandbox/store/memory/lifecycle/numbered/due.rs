use super::*;
use crate::agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope};

impl InMemorySandboxStore {
    /// Discover numbered cold Create under a current placement and store clock.
    pub fn due_numbered_cold_creates(
        &self,
        scope: &WorkScope<'_>,
        now_ms: i64,
        after: Option<&ScopedCursor<(i64, SandboxId)>>,
        limit: u16,
    ) -> Result<DuePage<SandboxId, (i64, SandboxId)>, SandboxStoreError> {
        if limit == 0
            || limit > MAX_PAGE_SIZE
            || after.is_some_and(|cursor| !scope.accepts_cursor(cursor))
        {
            return Err(SandboxStoreError::InvalidPage);
        }
        let state = self.lock();
        let mut due = Vec::new();
        for sandbox in state.sandboxes.values() {
            let Some(lease) = sandbox
                .in_flight_operation()
                .filter(|lease| lease.op_kind == MajorOpKind::ProvisionSandbox)
            else {
                continue;
            };
            let shard_id = crate::sandbox_shard_id(sandbox.id.as_str());
            if scope.buckets.binary_search(&shard_id).is_err()
                || sandbox.retirement_archive_pending()
                || sandbox.lifecycle.checkpoint_capture.is_some()
                || (lease.lease_until_ms > now_ms
                    && lease.owner_member != scope.member_instance_id
                    && lease.owner_member != CREATE_ADMISSION_MEMBER)
            {
                continue;
            }
            let ready_at = crate::seconds_from_rfc3339(&sandbox.work.ready_at)
                .and_then(|seconds| i64::try_from(seconds).ok())
                .and_then(|seconds| seconds.checked_mul(1_000))
                .ok_or_else(|| {
                    SandboxStoreError::Corrupt("invalid numbered Sandbox work time".into())
                })?;
            if ready_at > now_ms {
                continue;
            }
            let key = (ready_at, sandbox.id.clone());
            if after.is_none_or(|cursor| key > cursor.after) {
                due.push((key, shard_id));
            }
        }
        due.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        let limit = usize::from(limit);
        let next = (due.len() > limit).then(|| ScopedCursor {
            placement_revision: scope.placement_revision,
            after: due[limit - 1].0.clone(),
        });
        let candidates = due
            .into_iter()
            .take(limit)
            .map(|((_, id), shard_id)| ScopedCandidate {
                id: id.clone(),
                sandbox_id: id,
                shard_id,
                placement_revision: scope.placement_revision,
            })
            .collect();
        Ok(DuePage { candidates, next })
    }
}
