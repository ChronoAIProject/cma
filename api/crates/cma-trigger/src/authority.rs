//! Capability selection at Trigger and Launch boundaries.

use cma_types::Capability;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("authority_spec.rs");

// Rule — A caller may publish exactly when it has the PublishTriggers capability.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures trigger_publish_result(capabilities, forbidden, r)))]
pub fn require_trigger_publisher<E>(capabilities: &[Capability], forbidden: E) -> Result<(), E> {
    if capabilities.contains(&Capability::PublishTriggers) {
        Ok(())
    } else {
        Err(forbidden)
    }
}

// Rule — Either LaunchTriggers or CreateSandbox permits Launch admission.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures trigger_launch_result(capabilities, forbidden, r)))]
pub fn require_trigger_launcher<E>(capabilities: &[Capability], forbidden: E) -> Result<(), E> {
    if capabilities.contains(&Capability::LaunchTriggers)
        || capabilities.contains(&Capability::CreateSandbox)
    {
        Ok(())
    } else {
        Err(forbidden)
    }
}
