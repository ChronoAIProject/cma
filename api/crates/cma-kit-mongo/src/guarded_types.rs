use std::{error::Error, fmt};

use crate::guarded_error_rules::{guarded_error_view, GuardedErrorPayload, GuardedErrorView};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TransitionOutcome {
    Applied,
    Superseded,
    StaleFence,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FenceCheck {
    Current,
    Superseded,
    StaleFence,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreemptionOutcome {
    Applied { fence: u64 },
    Superseded,
    StaleFence,
}

/// Names under which a caller stores its lifecycle. The caller binds them once.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LifecycleSchema {
    /// Top-level generation compared by [`side_write_with_generation`](super::side_write_with_generation).
    pub generation: &'static str,
    /// Generation paths inside the record. A metadata write compares one and never changes either.
    pub nested_generations: [&'static str; 2],
    /// Statuses in which no claim, admission or ordinary metadata write can start.
    pub terminal: [&'static str; 3],
}

/// The nested generation that authorized a metadata write.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NestedGeneration {
    First,
    Second,
}

#[derive(Debug)]
pub enum GuardedWriteError {
    Invalid(String),
    Mongo(mongodb::error::Error),
}

impl GuardedWriteError {
    // formal: core — Borrow the error payload and apply the proved display and source projection. | MongoDB error boundary | The original driver error stays borrowed. | guarded_error_rules::guarded_error_view
    fn view(&self) -> GuardedErrorView<&str, &mongodb::error::Error> {
        let payload = match self {
            Self::Invalid(message) => GuardedErrorPayload::Invalid(message.as_str()),
            Self::Mongo(error) => GuardedErrorPayload::Mongo(error),
        };
        guarded_error_view(payload)
    }
}

impl fmt::Display for GuardedWriteError {
    // formal: core — Display the exact original payload using its original formatter. | formatting boundary | Formatter and MongoDB Error handle the spelling. | guarded_error_rules::guarded_error_view
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.view().displayed {
            GuardedErrorPayload::Invalid(message) => formatter.write_str(message),
            GuardedErrorPayload::Mongo(error) => error.fmt(formatter),
        }
    }
}

impl Error for GuardedWriteError {
    // formal: core — Expose exactly the original Mongo error when the projection has a source. | MongoDB error boundary | Rust coerces the borrowed error to the standard error trait. | guarded_error_rules::guarded_error_view
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        let source = self.view().source?;
        Some(source)
    }
}

impl From<mongodb::error::Error> for GuardedWriteError {
    // formal: no decision — Wrap the original MongoDB error in the Mongo variant.
    fn from(error: mongodb::error::Error) -> Self {
        Self::Mongo(error)
    }
}
