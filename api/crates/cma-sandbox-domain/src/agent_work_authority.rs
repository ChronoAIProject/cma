use cma_types::nonblank;

use crate::agent_operation_error::AgentOperationError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_work_authority_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentWorkAuthority {
    pub holder: String,
    pub fence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl AgentWorkAuthority {
    // Rule — Preserve the untrimmed holder and exact nonzero fence, or refuse invalid authority.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures agent_work_authority_rule(holder@, fence, &result),
    ))]
    pub fn new(holder: String, fence: u64) -> Result<AgentWorkAuthority, AgentOperationError> {
        if !nonblank(holder.as_str()) || fence == 0 {
            return Err(AgentOperationError::InvalidRequest(
                "agent work authority is invalid".to_owned(),
            ));
        }
        Ok(Self { holder, fence })
    }
}
