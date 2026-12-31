use std::{error::Error, fmt};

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

/// Location of the persisted generation that authorized a metadata write.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RuntimeGenerationField {
    AgentConversation,
    SandboxProvision,
}

impl RuntimeGenerationField {
    // formal: core — Read the path recorded for the supplied generation field. | guarded::rules::guarded_generation_path
    pub(super) fn path(self) -> &'static str {
        super::rules::guarded_generation_path(self)
    }
}

#[derive(Debug)]
pub enum GuardedWriteError {
    Invalid(String),
    Mongo(mongodb::error::Error),
}

impl fmt::Display for GuardedWriteError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(message) => formatter.write_str(message),
            Self::Mongo(error) => error.fmt(formatter),
        }
    }
}

impl Error for GuardedWriteError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Invalid(_) => None,
            Self::Mongo(error) => Some(error),
        }
    }
}

impl From<mongodb::error::Error> for GuardedWriteError {
    // formal: no decision — Wrap the original MongoDB error in the Mongo variant.
    fn from(error: mongodb::error::Error) -> Self {
        Self::Mongo(error)
    }
}
