//! Atomic insert handles fresh targets; conflicts retain the read-and-CAS claim path.
use super::*;

impl Journal {
    pub(in crate::turns::routed) async fn claim(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        worker: &str,
    ) -> Result<Lease, ExecutionError> {
        if worker.is_empty() || worker.len() > 128 {
            return Err(ExecutionError::Invalid);
        }
        let now = (self.clock)();
        if plan.retained_until <= now {
            return Err(ExecutionError::Expired);
        }
        let partition = match &self.partitions {
            Some(partitions) => Some(partitions.claim(plan, target).await?),
            None => None,
        };
        let mut fresh = TargetState {
            kind: KIND.into(),
            id: target.id.clone(),
            root: plan.admission_id.clone(),
            owner: plan.identity.owner.clone(),
            request_hash: plan.request_hash.clone(),
            retained_until: plan.retained_until,
            event_expires_at: target.launch.event.expires_at,
            phase: Phase::Pending,
            retry_not_before_ms: None,
            busy_retry_deadline_ms: None,
            deadline_ms: None,
            accepted_at_ms: None,
            timed_out: false,
            timeout_settled: false,
            binding_preparation: None,
            delivery: None,
            projection: None,
            body: None,
            ownership: Ownership {
                worker: worker.into(),
                claim: uuid::Uuid::new_v4().to_string(),
                epoch: 0,
                until: 0,
            },
            version: 0,
        };
        let deadline = plan
            .received_at_ms
            .unwrap_or_else(|| plan.admitted_at.saturating_mul(1000))
            .saturating_add(self.turn_timeout.as_millis().try_into().unwrap_or(i64::MAX));
        if self.partitions.is_none() && partition.is_none() {
            fresh.deadline_ms = Some(deadline);
            fresh.ownership.epoch = 1;
            fresh.ownership.until = now + LEASE_SECONDS;
            validate(&fresh, plan, target)?;
            if let Some(verified) = self.try_insert_state(&mut fresh).await? {
                return Ok(Lease {
                    state: fresh,
                    partition,
                    verified: Arc::new(std::sync::Mutex::new(Some(verified))),
                });
            }
            fresh.ownership.epoch = 0;
        }
        let existing = self.read::<TargetState>(&target.id).await?;
        let mut state = match existing {
            Some((mut state, version)) => {
                state.version = version;
                state
            }
            None => fresh,
        };
        validate(&state, plan, target)?;
        if state.deadline_ms.is_none() {
            state.deadline_ms = Some(
                if plan.received_at_ms.is_none() && matches!(state.phase, Phase::Accepted { .. }) {
                    (self.clock_ms)().saturating_add(
                        self.turn_timeout.as_millis().try_into().unwrap_or(i64::MAX),
                    )
                } else {
                    deadline
                },
            );
        } else if plan.received_at_ms.is_none()
            && !state.phase.terminal()
            && !matches!(state.phase, Phase::Accepted { .. })
        {
            state.deadline_ms = state.deadline_ms.map(|retained| retained.min(deadline));
        }
        // Re-entry uses the opaque lease, not a worker name. Two concurrent
        // invocations from one process must never both own the same target.
        if partition.is_none() && state.version > 0 && state.ownership.until > now {
            return Err(ExecutionError::Busy);
        }
        state.ownership = Ownership {
            worker: worker.into(),
            claim: uuid::Uuid::new_v4().to_string(),
            epoch: state
                .ownership
                .epoch
                .checked_add(1)
                .ok_or(ExecutionError::Corrupt)?,
            until: partition
                .as_ref()
                .map_or(now + LEASE_SECONDS, |token| token.until_seconds()),
        };
        let expected = (state.version > 0).then_some(state.version);
        let verified = self.write_state(&partition, &mut state, expected).await?;
        Ok(Lease {
            state,
            partition,
            verified: Arc::new(std::sync::Mutex::new(verified)),
        })
    }
}

#[cfg(test)]
#[path = "journal_claim_tests.rs"]
mod tests;
