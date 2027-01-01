//! One pre-dispatch receiver retry for an owned file read or conditional edit.
use std::{cell::Cell, future::Future, time::Duration};
use tokio::time::Instant;

use cma_runtime_wire::wire::RequestFrame;

use crate::file_receiver_retry_rules::{
    receiver_retry_accepts, receiver_retry_can_take, receiver_retry_window_seconds, RetryFrame,
    RetryOperation,
};

struct Budget {
    deadline: Instant,
    used: Cell<bool>,
    operation: RetryOperation,
}

tokio::task_local! { static BUDGET: Budget; }

// formal: core — Scope the original read retry and preserve the caller future. | file_receiver_retry_rules::receiver_retry_window_seconds
pub async fn scope_read<T>(execute: impl Future<Output = T>) -> T {
    scope(RetryOperation::Read, execute).await
}

// formal: core — Scope the original conditional write retry and preserve the caller future. | file_receiver_retry_rules::receiver_retry_window_seconds
pub async fn scope_conditional_write<T>(execute: impl Future<Output = T>) -> T {
    scope(RetryOperation::ConditionalWrite, execute).await
}

// formal: core — Set the proved window and start with an unused retry. | file_receiver_retry_rules::receiver_retry_window_seconds
async fn scope<T>(operation: RetryOperation, execute: impl Future<Output = T>) -> T {
    BUDGET
        .scope(
            Budget {
                deadline: Instant::now() + Duration::from_secs(receiver_retry_window_seconds()),
                used: Cell::new(false),
                operation,
            },
            execute,
        )
        .await
}

// formal: core — Project the original wire frame, then return the scoped deadline only when its proved rule allows it. | file_receiver_retry_rules::receiver_retry_accepts
pub fn deadline(request: &RequestFrame) -> Option<Instant> {
    let (operation, deadline) = BUDGET
        .try_with(|budget| (budget.operation, budget.deadline))
        .ok()?;
    let frame = match request {
        RequestFrame::RuntimeStatus(_) => RetryFrame::Status,
        RequestFrame::ListAgentFiles(_) => RetryFrame::ListFiles,
        RequestFrame::ReadAgentFile(_) => RetryFrame::ReadFile,
        RequestFrame::WriteAgentFile(edit) => RetryFrame::WriteFile {
            directory: edit.directory,
            expected: edit.expected_sha256.as_deref().map(str::as_bytes),
        },
        _ => RetryFrame::Other,
    };
    receiver_retry_accepts(operation, frame).then_some(deadline)
}

// formal: core — Consume the single retry according to the observed remaining duration and prior use. | file_receiver_retry_rules::receiver_retry_can_take
pub fn take() -> bool {
    let Ok((deadline, used)) = BUDGET.try_with(|budget| (budget.deadline, budget.used.get()))
    else {
        return false;
    };
    let remaining = deadline
        .checked_duration_since(Instant::now())
        .map(|time| (time.as_secs(), time.subsec_nanos()));
    let consumed = receiver_retry_can_take(remaining, used);
    if consumed {
        BUDGET.with(|budget| budget.used.set(true));
    }
    consumed
}
