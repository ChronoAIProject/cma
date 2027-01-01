//! What one attempt to run a claimed command reported.

use cma_sandbox_domain::command_failure_code::CommandFailureCode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandAttempt {
    Finished,
    Retry,
    RetryAttachment,
    Reject(CommandFailureCode),
}
