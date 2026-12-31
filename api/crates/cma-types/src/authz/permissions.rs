//! A grant adds just its own bit, including when repeated. The set adapter
//! folds this step so a caller can supply an iterator of unbounded length.
use super::Capability::{self, *};
use crate::CoreError;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("permissions_spec.rs");

pub const ALL: [Capability; 17] = [
    CreateSandbox,
    UseOwnSandboxes,
    DeleteOwnSandbox,
    ManageOwnProfiles,
    ManageOwnBots,
    PublishTriggers,
    LaunchTriggers,
    ReadAllSandboxes,
    ControlAnySandbox,
    ReadRuntimeInventory,
    ReadEventLog,
    ReadActivityLog,
    ReadUserDirectory,
    ConfigurePlatform,
    ManageGatewayRecords,
    ManageProviderBindings,
    UseBindingConversations,
];

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures added(mask, item, r)))]
pub fn grants(mask: u32, item: Capability) -> u32 {
    mask | grant_bit(item)
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == bit_for(item)))]
pub fn grant_bit(item: Capability) -> u32 {
    match item {
        CreateSandbox => 1,
        UseOwnSandboxes => 2,
        DeleteOwnSandbox => 4,
        ManageOwnProfiles => 8,
        ManageOwnBots => 16,
        PublishTriggers => 32,
        LaunchTriggers => 64,
        ReadAllSandboxes => 128,
        ControlAnySandbox => 256,
        ReadRuntimeInventory => 512,
        ReadEventLog => 1024,
        ReadActivityLog => 2048,
        ReadUserDirectory => 4096,
        ConfigurePlatform => 8192,
        ManageGatewayRecords => 16384,
        ManageProviderBindings => 32768,
        UseBindingConversations => 65536,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == in_mask(mask, item)))]
pub fn granted(mask: u32, item: Capability) -> bool {
    mask & grant_bit(item) != 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == permitted(caps, requested)))]
pub fn allows(caps: &[Capability], requested: Capability) -> bool {
    caps.contains(&requested)
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures required(caps, requested, r)))]
pub fn require(caps: &[Capability], requested: Capability) -> Result<(), CoreError> {
    if allows(caps, requested) {
        Ok(())
    } else {
        Err(CoreError::Forbidden)
    }
}
