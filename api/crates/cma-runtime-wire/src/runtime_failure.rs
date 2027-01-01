//! Concrete refusal evidence shared at the sandbox boundary.

/// A native claim readiness observation that carries no replacement authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NativeClaimGuardReason {
    #[error("readiness deadline reached after a validated pending observation")]
    Pending,
    #[error("native pool member is not ready after its owned runtime has started")]
    RunningMemberPending,
    #[error("readiness deadline reached")]
    TimedOut,
    #[error("runtime pod is unschedulable")]
    Unschedulable,
    #[error("runtime container is in CrashLoopBackOff")]
    CrashLoop,
    #[error("runtime container cannot start")]
    ContainerBlocked,
    #[error("runtime container restarted during readiness observation")]
    Restarting,
    #[error("runtime Pod or Sandbox is terminal or being removed")]
    Inactive,
}

/// Exact image-contract admission failure.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("runtime image {image} has contract label {found:?}; expected exactly {expected}")]
pub struct RuntimeContractMismatch {
    pub image: String,
    pub expected: String,
    pub found: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeCapacityReason {
    Exhausted,
    QueueFull,
    QueueTimedOut,
    NativeHttpSessions,
}
impl RuntimeCapacityReason {
    // formal: no decision — Emit the fixed, distinct label of each unit variant.
    pub fn label(self) -> &'static str {
        match self {
            RuntimeCapacityReason::Exhausted => "exhausted",
            RuntimeCapacityReason::QueueFull => "queue_full",
            RuntimeCapacityReason::QueueTimedOut => "queue_timed_out",
            RuntimeCapacityReason::NativeHttpSessions => "native_http_sessions",
        }
    }
}

/// An error reported while validating supervisor wire values.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WireValueError {
    #[error("runtime rejected request: {0}")]
    Rejected(String),
    #[error("runtime unavailable: {0}")]
    Unavailable(String),
}
