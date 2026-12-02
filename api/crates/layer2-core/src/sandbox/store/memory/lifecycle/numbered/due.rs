use super::*;
use crate::agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope};

impl InMemorySandboxStore {
    /// Acquire the current numbered operation against the supplied store clock.
    /// A takeover retains the admitted deadline and original effect keys.
    pub fn claim_numbered_sandbox_operation(
        &self,
        id: &SandboxId,
        member: &str,
        now_ms: i64,
    ) -> Result<Option<Sandbox>, SandboxStoreError> {
        self.claim_numbered_sandbox_operation_for(id, member, now_ms, |_| true)
    }

    /// Claim only a kind the scoped worker can execute. Check the kind under
    /// the same lock as the lease change so discovery cannot authorize a later operation.
    pub fn claim_numbered_sandbox_operation_for(
        &self,
        id: &SandboxId,
        member: &str,
        now_ms: i64,
        supports: impl FnOnce(MajorOpKind) -> bool,
    ) -> Result<Option<Sandbox>, SandboxStoreError> {
        let mut state = self.lock();
        let Some(current) = state.sandboxes.get_mut(id) else {
            return Ok(None);
        };
        if current.retirement_archive_pending() || current.lifecycle.checkpoint_capture.is_some() {
            return Ok(None);
        }
        let Some(lease) = current
            .in_flight_operation()
            .filter(|lease| supports(lease.op_kind))
        else {
            return Ok(None);
        };
        let ready_at = crate::seconds_from_rfc3339(&current.work.ready_at)
            .ok_or_else(|| SandboxStoreError::Corrupt("invalid sandbox work time".into()))?;
        if i128::from(ready_at) * 1_000 > i128::from(now_ms) {
            return Ok(None);
        }
        let local = lease.owner_member == member;
        if lease.lease_until_ms > now_ms && (local || !unassigned(lease)) {
            return Ok(local.then(|| current.clone()));
        }
        let next = if local {
            lease.reacquire_expired(now_ms)
        } else {
            lease.take_over(member.to_owned(), now_ms)
        }
        .ok_or(SandboxStoreError::Conflict)?;
        current.hydrate_operation_lease(Some(next));
        Ok(Some(current.clone()))
    }

    /// Discover supported numbered work under the current placement and store clock.
    pub fn due_numbered_sandbox_operations(
        &self,
        scope: &WorkScope<'_>,
        now_ms: i64,
        after: Option<&ScopedCursor<(i64, SandboxId)>>,
        limit: u16,
        supports: impl Fn(MajorOpKind) -> bool,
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
                .filter(|lease| supports(lease.op_kind))
            else {
                continue;
            };
            let shard_id = crate::sandbox_shard_id(sandbox.id.as_str());
            if scope.buckets.binary_search(&shard_id).is_err()
                || sandbox.retirement_archive_pending()
                || sandbox.lifecycle.checkpoint_capture.is_some()
                || (lease.lease_until_ms > now_ms
                    && lease.owner_member != scope.member_instance_id
                    && !unassigned(lease))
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

fn unassigned(lease: &ActiveOpLease) -> bool {
    lease.owner_member == ADMISSION_MEMBER
        && lease.op_fence == lease.originating_fence()
        && lease.phase == OpExecPhase::Executing
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::lifecycle_test_support::{retained_launch_home, sandbox, NOW};
    use layer3_adapter::{RuntimeHandle, RuntimeTransitionAction, RuntimeTransitionPermit};

    #[tokio::test]
    async fn retained_transition_replays_the_first_permit_after_takeover() {
        let store = InMemorySandboxStore::default();
        let now = i64::try_from(crate::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1_000;
        let mut pausing = sandbox();
        pausing.status = SandboxStatus::Pausing;
        pausing.lifecycle.home = Some(Box::new(retained_launch_home(&pausing.id)));
        pausing.lifecycle.runtime_generation_high_water = 1;
        let runtime = pausing.runtime.as_mut().unwrap();
        runtime.provision_generation = Some(1);
        runtime.boot_id = Some("a".repeat(32));
        let handle = RuntimeHandle(runtime.runtime_id.clone());
        let lease = ActiveOpLease::successor(
            None,
            "pause:fixture".into(),
            MajorOpKind::PauseSandbox,
            ADMISSION_MEMBER.into(),
            now,
        )
        .unwrap();
        pausing.hydrate_operation_lease(Some(lease));
        store.create_sandbox(pausing.clone()).await.unwrap();

        let first = store
            .claim_numbered_sandbox_operation_for(&pausing.id, "first", now, |kind| {
                kind == MajorOpKind::PauseSandbox
            })
            .unwrap()
            .unwrap();
        let old = first.in_flight_operation().unwrap();
        let permit = RuntimeTransitionPermit {
            runtime: handle,
            generation: 1,
            controller_uid: "fixture-controller".into(),
            resource_version: "first-version".into(),
            operation_id: old
                .effect_keys(pausing.id.as_str())
                .supervisor_operation_key("pause.suspend")
                .to_string(),
            action: RuntimeTransitionAction::Suspend,
        };
        assert_eq!(
            store.numbered_retained_transition_permit(&first, old, now, None),
            Ok(None)
        );
        assert_eq!(
            store.numbered_retained_transition_permit(&first, old, now, Some(&permit)),
            Ok(Some(permit.clone()))
        );

        let takeover_at = old.lease_until_ms;
        let successor = store
            .claim_numbered_sandbox_operation(&pausing.id, "successor", takeover_at)
            .unwrap()
            .unwrap();
        let current = successor.in_flight_operation().unwrap();
        assert_eq!(current.op_fence, old.op_fence + 1);
        assert_eq!(current.deadline_at_ms, old.deadline_at_ms);
        assert_eq!(successor.revision, first.revision);
        assert_eq!(
            store.numbered_retained_transition_permit(&first, old, takeover_at, None),
            Err(SandboxStoreError::Conflict)
        );
        let changed = RuntimeTransitionPermit {
            resource_version: "later-version".into(),
            ..permit.clone()
        };
        assert_eq!(
            store.numbered_retained_transition_permit(
                &successor,
                current,
                takeover_at,
                Some(&changed)
            ),
            Ok(Some(permit))
        );
    }
}
