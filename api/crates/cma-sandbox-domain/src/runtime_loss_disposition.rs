//! Preserve unfinished retained Agent custody across a lost runtime.

use crate::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_loss_disposition_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeLossDisposition {
    PreservePending,
    PauseConversation,
    Stop,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_loss_disposition_rule(retained_home, status, stop_requested, has_conversation, result)))]
pub fn runtime_loss_disposition(
    retained_home: bool,
    status: AgentStatus,
    stop_requested: bool,
    has_conversation: bool,
) -> RuntimeLossDisposition {
    if !retained_home {
        return RuntimeLossDisposition::Stop;
    }
    if matches!(status, AgentStatus::Starting | AgentStatus::Stopping) || stop_requested {
        RuntimeLossDisposition::PreservePending
    } else if has_conversation {
        RuntimeLossDisposition::PauseConversation
    } else {
        RuntimeLossDisposition::Stop
    }
}
