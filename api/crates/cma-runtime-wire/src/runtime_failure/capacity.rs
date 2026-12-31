//! Runtime capacity evidence shared with consumers of the adapter's refusal.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("capacity_spec.rs");

/// The capacity dimension shared by adapter implementations and upper layers.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeCapacityKind {
    Stream,
    Request,
}

impl RuntimeCapacityKind {
    // Rule — Keep the two exact capacity kind labels.
    #[cfg_attr(verus_keep_ghost, verus_spec(label => ensures runtime_capacity_kind_label(self, label)))]
    pub fn label(self) -> &'static str {
        match self {
            Self::Stream => "stream",
            Self::Request => "request",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeWorkloadClass {
    Ordinary,
    Continuity,
    Control,
}

impl RuntimeWorkloadClass {
    // Rule — Keep the three exact admitted workload class labels.
    #[cfg_attr(verus_keep_ghost, verus_spec(label => ensures runtime_workload_class_label(self, label)))]
    pub fn label(self) -> &'static str {
        match self {
            Self::Ordinary => "ordinary",
            Self::Continuity => "continuity",
            Self::Control => "control",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeCapacityReason {
    Exhausted,
    QueueFull,
    QueueTimedOut,
    NativeHttpSessions,
}

impl RuntimeCapacityReason {
    // Rule — Keep the four exact capacity reason labels.
    #[cfg_attr(verus_keep_ghost, verus_spec(label => ensures runtime_capacity_reason_label(self, label)))]
    pub fn label(self) -> &'static str {
        match self {
            Self::Exhausted => "exhausted",
            Self::QueueFull => "queue_full",
            Self::QueueTimedOut => "queue_timed_out",
            Self::NativeHttpSessions => "native_http_sessions",
        }
    }
}

/// Transient local capacity, never evidence that a runtime or receipt was lost.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
#[cfg_attr(not(verus_keep_ghost), error("{code}: {reason}", code = self.code(), reason = .reason.label()))]
pub struct RuntimeCapacityFailure {
    pub kind: RuntimeCapacityKind,
    pub class: RuntimeWorkloadClass,
    pub reason: RuntimeCapacityReason,
}

impl RuntimeCapacityFailure {
    // Rule — The original failure dimension alone fixes the public capacity code.
    #[cfg_attr(verus_keep_ghost, verus_spec(code => ensures runtime_capacity_failure_code(self.kind, code)))]
    pub fn code(self) -> &'static str {
        match self.kind {
            RuntimeCapacityKind::Stream => "runtime_stream_capacity_exhausted",
            RuntimeCapacityKind::Request => "runtime_request_capacity_exhausted",
        }
    }
}
