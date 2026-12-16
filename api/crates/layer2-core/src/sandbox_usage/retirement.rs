use super::*;

#[derive(Debug, Default, Clone, Copy)]
pub struct RetirementUsageLimits {
    pub compute_until: Option<u64>,
    pub disk_until: Option<u64>,
}

pub fn close_retirement(
    previous: &SandboxUsage,
    sandbox: &Sandbox,
    source_seq: u64,
    at: &str,
    limits: RetirementUsageLimits,
) -> Result<Vec<(SandboxUsage, UsageEvent)>, UsageError> {
    if previous.status != "retiring"
        || sandbox.status != SandboxStatus::Retired
        || previous.sandbox_id != sandbox.id
        || previous.owner != sandbox.owner
    {
        return Err(UsageError::Conflict);
    }
    let start = previous.last_observed_at;
    let end = timestamp(at)?.max(start);
    let cutoff = |value: Option<u64>| value.unwrap_or(start).clamp(start, end);
    let compute = cutoff(limits.compute_until);
    let disk = cutoff(limits.disk_until);
    let allocation_at = |at: u64| {
        let mut allocation = previous.allocation.clone();
        if at >= compute {
            allocation = allocation.without_compute();
        }
        if at >= disk {
            allocation.disk_gib = 0;
        }
        allocation
    };
    let mut ends = vec![compute, disk, end];
    ends.sort_unstable();
    ends.dedup();
    let mut state = previous.clone();
    let mut events = Vec::with_capacity(ends.len());
    for until in ends {
        let final_event = until == end;
        let from = state.last_observed_at;
        if until == from && !final_event {
            continue;
        }
        let allocation = allocation_at(from);
        let next_allocation = allocation_at(until);
        let quantity = allocation.usage(until - from)?;
        state.revision = state.revision.checked_add(1).ok_or(UsageError::Overflow)?;
        state.source_seq = source_seq;
        state.source_revision = sandbox.revision;
        state.last_observed_at = until;
        state.allocation = next_allocation.clone();
        state.totals = state.totals.checked_add(&quantity)?;
        if final_event {
            state.status = "retired".into();
        }
        let event = UsageEvent {
            sandbox_id: state.sandbox_id.clone(),
            owner: state.owner.clone(),
            revision: state.revision,
            source_seq,
            kind: if final_event {
                UsageEventKind::Terminated
            } else {
                UsageEventKind::ResourcesChanged
            },
            started_at: from,
            ended_at: until,
            allocation,
            next_allocation,
            status: state.status.clone(),
            quantity,
        };
        events.push((state.clone(), event));
    }
    Ok(events)
}
