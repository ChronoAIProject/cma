//! Retain the failed read within one Agent event poll. The caller decides
//! whether the poll ends the stream and emits the redacted failure.
use super::AgentReadError;
use crate::resource_access::{ResourceAccessError, ResourceAccessStoreError};
use std::{cell::Cell, future::Future};

pub const TARGET: &str = "cma_agent_event_read";

pub fn enabled() -> bool {
    tracing::enabled!(target: TARGET, tracing::Level::DEBUG)
}

#[derive(Clone, Copy)]
pub struct ReadFailure {
    pub phase: &'static str,
    pub cause: &'static str,
}

struct ReadTrace {
    phase: Cell<&'static str>,
    failure: Cell<Option<ReadFailure>>,
    timed_out: Cell<bool>,
}

tokio::task_local! {
    static TRACE: ReadTrace;
}

pub async fn observe<T, E>(
    phase: &'static str,
    read: impl Future<Output = Result<T, E>>,
) -> (Result<T, E>, Option<ReadFailure>) {
    if !enabled() {
        return (read.await, None);
    }
    TRACE
        .scope(
            ReadTrace {
                phase: Cell::new(phase),
                failure: Cell::new(None),
                timed_out: Cell::new(false),
            },
            async {
                let result = read.await;
                let failure = result.is_err().then(|| {
                    TRACE.with(|trace| {
                        trace.failure.get().unwrap_or(ReadFailure {
                            phase: trace.phase.get(),
                            cause: "unclassified",
                        })
                    })
                });
                (result, failure)
            },
        )
        .await
}

#[doc(hidden)]
pub fn phase(phase: &'static str) {
    let _ = TRACE.try_with(|trace| {
        trace.phase.set(phase);
        trace.timed_out.set(false);
    });
}

#[doc(hidden)]
pub fn failed(error: &AgentReadError) {
    let _ = TRACE.try_with(|trace| {
        if trace.timed_out.get() {
            return;
        }
        let cause = match error {
            AgentReadError::Access(ResourceAccessError::Store(
                ResourceAccessStoreError::Unavailable,
            )) => "resource_store_unavailable",
            AgentReadError::Access(ResourceAccessError::Store(
                ResourceAccessStoreError::Conflict,
            )) => "resource_authority_changed",
            AgentReadError::Access(ResourceAccessError::Membership(_)) => "membership",
            _ => error.code(),
        };
        trace.failure.set(Some(ReadFailure {
            phase: trace.phase.get(),
            cause,
        }));
    });
}

pub(crate) fn deadline() {
    let _ = TRACE.try_with(|trace| {
        trace.timed_out.set(true);
        trace.failure.set(Some(ReadFailure {
            phase: trace.phase.get(),
            cause: "read_deadline",
        }));
    });
}
