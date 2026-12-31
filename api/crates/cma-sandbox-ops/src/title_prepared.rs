//! Fence the original prepared title at send and result delivery.

use std::future::Future;

use layer2_core::sandbox::{
    AgentTitleGenerationError, AgentTitleGenerationResponse, PreparedAgentTitle,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("title_prepared_spec.rs");

// formal: core — Require original title custody before dispatch and before delivering its successful response. | title_prepared::title_custody_payload
pub async fn dispatch_fenced_title<Check>(
    inner: Box<dyn PreparedAgentTitle>,
    is_current: impl Fn() -> Check,
) -> Result<AgentTitleGenerationResponse, AgentTitleGenerationError>
where
    Check: Future<Output = bool>,
{
    let prepared = title_custody_payload(is_current().await, inner)
        .ok_or_else(AgentTitleGenerationError::unavailable)?;
    let response = prepared.dispatch().await?;
    title_custody_payload(is_current().await, response)
        .ok_or_else(AgentTitleGenerationError::unavailable)
}

// Rule — Current custody releases the exact supplied value. Lost custody releases nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_custody_payload_rule(current, value, result)))]
pub fn title_custody_payload<T>(current: bool, value: T) -> Option<T> {
    if current {
        Some(value)
    } else {
        None
    }
}
