use cma_sandbox_domain::command_failure_code::CommandFailureCode;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// Preparation failures retain their retry/terminal distinction across adapters.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum CommandPreparationError {
    #[cfg_attr(
        not(verus_keep_ghost),
        error("revival authority is temporarily unavailable")
    )]
    AuthorityUnavailable,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("command or lifecycle state changed; recheck current authority")
    )]
    StateChanged,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("revival dependency is temporarily unavailable")
    )]
    DependencyUnavailable,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("command preparation exceeded its IO bound")
    )]
    TimedOut,
    #[cfg_attr(not(verus_keep_ghost), error("command preparation refused: {0:?}"))]
    Rejected(CommandFailureCode),
}
