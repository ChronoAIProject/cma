//! Gate retained channel details on current bridge management.

use cma_types::resource_access::{AccessError, ResourceCapability};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("read_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ChannelReadPlan<P> {
    pub capability: ResourceCapability,
    pub history: Option<P>,
}

/// History requires management authority before the store is queried.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_requested_capability_rule(history, result)))]
pub fn channel_requested_capability<P>(history: &Option<P>) -> ResourceCapability {
    if history.is_some() {
        ResourceCapability::ManageBridge
    } else {
        ResourceCapability::ViewDetails
    }
}

/// Use the authority observed after initial admission to select and fence the read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_read_plan_rule(manage_bridge, history, result)))]
pub fn channel_read_plan<P>(
    manage_bridge: bool,
    history: Option<P>,
) -> Result<ChannelReadPlan<P>, AccessError> {
    if manage_bridge {
        Ok(ChannelReadPlan {
            capability: ResourceCapability::ManageBridge,
            history,
        })
    } else if history.is_some() {
        Err(AccessError::Forbidden)
    } else {
        Ok(ChannelReadPlan {
            capability: ResourceCapability::ViewDetails,
            history: None,
        })
    }
}

/// Broad readers receive no retained binding references or event rows.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_read_disclosure_rule(capability, bindings, history, result)))]
pub fn channel_read_disclosure<B, H>(
    capability: ResourceCapability,
    bindings: B,
    history: Option<H>,
) -> (Option<B>, Option<H>) {
    match capability {
        ResourceCapability::ManageBridge => (Some(bindings), history),
        _ => (None, None),
    }
}
