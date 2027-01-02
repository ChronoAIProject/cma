//! Restart execution, publication and rollback decisions.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_agent_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestartTimer {
    Rollback,
    Cutoff { remaining_ms: u64 },
    OpenTimeout,
}

// Rule — Reserve 4,000 ms for rollback, saturate signed time and give the cutoff every tie.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures restart_timer_result(deadline_ms, now_ms, open_timeout_ns, result)
))]
pub fn restart_timer(deadline_ms: i64, now_ms: i64, open_timeout_ns: u128) -> RestartTimer {
    let remaining = i128::from(deadline_ms) - i128::from(now_ms) - 4_000;
    if remaining <= 0 {
        return RestartTimer::Rollback;
    }
    let remaining_ms = if remaining > i128::from(i64::MAX) {
        i64::MAX as u64
    } else {
        remaining as u64
    };
    if u128::from(remaining_ms) * 1_000_000 <= open_timeout_ns {
        RestartTimer::Cutoff { remaining_ms }
    } else {
        RestartTimer::OpenTimeout
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustodyLoss {
    Expired,
    Withdrawn,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RestartObservation<T, E> {
    CutoffTimer,
    OpenTimer,
    Custody(CustodyLoss),
    Attached(T),
    StaleFence,
    AccessRevoked,
    Failed(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RestartAction<T, E> {
    Continue(T),
    Rollback,
    StaleFence,
    Superseded,
    SampleClock(RestartPending<E>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RestartPending<E> {
    OpenTimer,
    Custody(CustodyLoss),
    Failed(E),
}

// Rule — Only an Open timer, lost custody or an ordinary provider failure requires a new clock sample.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures restart_observation_result(observation, action)))]
pub fn restart_observation<T, E>(observation: RestartObservation<T, E>) -> RestartAction<T, E> {
    match observation {
        RestartObservation::CutoffTimer => RestartAction::Rollback,
        RestartObservation::Attached(reply) => RestartAction::Continue(reply),
        RestartObservation::StaleFence => RestartAction::StaleFence,
        RestartObservation::AccessRevoked => RestartAction::Superseded,
        RestartObservation::OpenTimer => RestartAction::SampleClock(RestartPending::OpenTimer),
        RestartObservation::Custody(loss) => {
            RestartAction::SampleClock(RestartPending::Custody(loss))
        }
        RestartObservation::Failed(error) => {
            RestartAction::SampleClock(RestartPending::Failed(error))
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestartRecovery {
    Rollback,
    StaleFence,
    Retry,
}

// Rule — At the cutoff even withdrawal requires rollback. Earlier withdrawal alone is stale custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures restart_recovery_result(pending, cutoff_ms, sample, result)
))]
pub fn restart_recovery<E, C>(
    pending: &RestartPending<E>,
    cutoff_ms: i64,
    sample: Result<i64, C>,
) -> Result<RestartRecovery, C> {
    let now_ms = sample?;
    if now_ms >= cutoff_ms {
        Ok(RestartRecovery::Rollback)
    } else if matches!(pending, RestartPending::Custody(CustodyLoss::Withdrawn)) {
        Ok(RestartRecovery::StaleFence)
    } else {
        Ok(RestartRecovery::Retry)
    }
}

// Rule — Only a recorded conversation generation can advance and it advances exactly once.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_generation_result(recorded, result)))]
pub fn restart_generation(recorded: Option<u64>) -> Option<u64> {
    recorded?.checked_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RestartReady<E> {
    Applied,
    StaleFence,
    Superseded,
    Failed(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RestartPublication<E> {
    Activate,
    ReleaseStale,
    ReleaseAndSample,
    ReleaseFailed(E),
}

// Rule — An applied write authorizes activation. Release all other staged attachments before any clock read.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures restart_publication_result(write, action)))]
pub fn restart_publication<E>(write: RestartReady<E>) -> RestartPublication<E> {
    match write {
        RestartReady::Applied => RestartPublication::Activate,
        RestartReady::StaleFence => RestartPublication::ReleaseStale,
        RestartReady::Superseded => RestartPublication::ReleaseAndSample,
        RestartReady::Failed(error) => RestartPublication::ReleaseFailed(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RestartFollowup {
    RecordChoices,
    RecoverAttachment,
}

// Rule — Activation failure requires recovery of the committed attachment, never another Ready write.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures restart_followup_result(activation, action)))]
pub fn restart_followup<E>(activation: Result<(), E>) -> RestartFollowup {
    if activation.is_ok() {
        RestartFollowup::RecordChoices
    } else {
        RestartFollowup::RecoverAttachment
    }
}

// Rule — Retry a deadline reservation once only when the server is at most two seconds behind.
#[cfg_attr(verus_keep_ghost, verus_spec(wait => ensures restart_skew_result(cutoff_ms, server_ms, wait)))]
pub fn restart_skew_ms(cutoff_ms: i64, server_ms: i64) -> Option<u64> {
    let lag = i128::from(cutoff_ms) - i128::from(server_ms);
    if lag > 0 && lag <= 2_000 {
        Some(lag as u64 + 1)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RestartAttachmentStep<L, E> {
    GenerationConflict,
    CheckCapability,
    ReserveRollback,
    ReadCustody,
    RefuseCustody(E),
    Stage { generation: u64, lease: L },
}

// Rule — A Restart stages an attachment only after its next generation, the offered capabilities and fresh custody have qualified, in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures restart_attachment_rule(generation, capability, custody, step)))]
pub fn restart_attachment_step<L, E>(
    generation: Option<u64>,
    capability: Option<bool>,
    custody: Option<Result<L, E>>,
) -> RestartAttachmentStep<L, E> {
    let Some(generation) = generation else {
        return RestartAttachmentStep::GenerationConflict;
    };
    match capability {
        None => return RestartAttachmentStep::CheckCapability,
        Some(false) => return RestartAttachmentStep::ReserveRollback,
        Some(true) => {}
    }
    match custody {
        None => RestartAttachmentStep::ReadCustody,
        Some(Err(error)) => RestartAttachmentStep::RefuseCustody(error),
        Some(Ok(lease)) => RestartAttachmentStep::Stage { generation, lease },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RestartEntry<E> {
    ResumeRollback,
    SampleClock,
    Execute,
    ReserveRollback,
    InvalidClock(E),
}

// Rule — Resume a reserved rollback without reading time. An executing Restart reserves rollback at the cutoff, including equality.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures restart_entry_rule(rolling_back, deadline, now, step)))]
pub fn restart_entry<E>(
    rolling_back: bool,
    deadline: i64,
    now: Option<Result<i64, E>>,
) -> RestartEntry<E> {
    if rolling_back {
        return RestartEntry::ResumeRollback;
    }
    match now {
        None => RestartEntry::SampleClock,
        Some(Err(error)) => RestartEntry::InvalidClock(error),
        Some(Ok(now)) if i128::from(now) + 4_000 >= i128::from(deadline) => {
            RestartEntry::ReserveRollback
        }
        Some(Ok(_)) => RestartEntry::Execute,
    }
}
