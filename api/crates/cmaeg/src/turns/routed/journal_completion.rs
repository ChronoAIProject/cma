//! Completion and local ownership release share one CAS after every effect settles.
use super::{ExecutionError, Journal, Lease, Phase};

fn completed_phase(lease: &Lease, response_id: &str) -> Result<Phase, ExecutionError> {
    let Phase::Accepted {
        response_id: expected,
        durable_cursor,
    } = &lease.state.phase
    else {
        return Err(ExecutionError::Invalid);
    };
    if expected != response_id
        || !lease.state.delivery.as_ref().is_some_and(|checkpoint| {
            checkpoint.status.settled()
                && Some(checkpoint.cursor) == *durable_cursor
                && checkpoint.terminal
        })
    {
        return Err(ExecutionError::Invalid);
    }
    Ok(Phase::Completed {
        response_id: response_id.into(),
        durable_cursor: *durable_cursor,
    })
}

impl Journal {
    /// All provider events and platform effects must already be durably settled.
    pub async fn complete(
        &self,
        lease: &mut Lease,
        response_id: &str,
    ) -> Result<(), ExecutionError> {
        let phase = completed_phase(lease, response_id)?;
        self.transition(lease, phase).await?;
        self.observe_completed(lease);
        Ok(())
    }

    /// True is a confirmed receipt for both completion and nonreplica release.
    pub(in crate::turns::routed) async fn complete_for_executor(
        &self,
        lease: &mut Lease,
        response_id: &str,
    ) -> Result<bool, ExecutionError> {
        if self.partitions.is_some() || lease.partition.is_some() {
            self.complete(lease, response_id).await?;
            return Ok(false);
        }
        let phase = completed_phase(lease, response_id)?;
        self.guard(lease).await?;
        let mut next = lease.state.clone();
        next.phase = phase;
        next.ownership.until = (self.clock)();
        self.commit(lease, next).await?;
        self.observe_completed(lease);
        Ok(true)
    }

    pub(in crate::turns::routed) fn observe_completed(&self, lease: &Lease) {
        if let Some(measurement) = &self.start_measurement {
            measurement.completed(&lease.state.root);
        }
    }
}

#[cfg(test)]
#[path = "journal_completion_tests.rs"]
mod tests;
