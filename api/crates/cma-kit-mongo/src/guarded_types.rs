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
pub enum PreemptionOutcome {
    Applied { fence: u64 },
    Superseded,
    StaleFence,
}

/// Location of the persisted generation that authorized a metadata write.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RuntimeGenerationField {
    AgentConversation,
    SandboxProvision,
}

impl RuntimeGenerationField {
    pub(super) fn path(self) -> &'static str {
        match self {
            Self::AgentConversation => "record.conversation.runtime_generation",
            Self::SandboxProvision => "record.runtime.provision_generation",
        }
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
    fn from(error: mongodb::error::Error) -> Self {
        Self::Mongo(error)
    }
}
