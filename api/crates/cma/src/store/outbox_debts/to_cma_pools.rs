//! Definitions that move to `cma-pools`.

use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InsertOutcome {
    Inserted,
    Existing(OutboxStatus),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GuardOutcome {
    Applied(OutboxStatus),
    Existing(OutboxStatus),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WriteDisposition {
    Applied(OutboxStatus),
    Superseded,
}
