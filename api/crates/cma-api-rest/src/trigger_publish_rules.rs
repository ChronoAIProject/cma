//! REST response decisions for Trigger publication routes.

use cma_types::Capability;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("trigger_publish_rules_spec.rs");

/// Apply public preview cache headers to successful and missing responses.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures public_preview_cache_rule(status, result)))]
pub fn public_preview_cache(status: u16) -> bool {
    matches!(status, 200 | 404)
}

/// The request operation and, where present, its original Trigger identifier.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TriggerWrite<'a> {
    Create,
    Update(&'a str),
    Delete(&'a str),
    Publish(&'a str),
    Retire(&'a str),
    CreatePlacement(&'a str),
    RetirePlacement(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TriggerWriteAuthority<'a> {
    Publisher,
    ExistingOwner(&'a str),
}

/// Select the capability or exact owner read required before the command claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trigger_write_authority_rule(command, result)))]
pub fn trigger_write_authority(command: TriggerWrite<'_>) -> TriggerWriteAuthority<'_> {
    match command {
        TriggerWrite::Create | TriggerWrite::Delete(_) => TriggerWriteAuthority::Publisher,
        TriggerWrite::Update(id)
        | TriggerWrite::Publish(id)
        | TriggerWrite::Retire(id)
        | TriggerWrite::CreatePlacement(id)
        | TriggerWrite::RetirePlacement(id) => TriggerWriteAuthority::ExistingOwner(id),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TriggerCommandStage<G, T, R> {
    ReturnResponse(R),
    RetainBodyRefusal(G, R),
    Execute(G, T),
}

/// Select the original retained reply, body refusal or command with its acquired guard.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trigger_command_stage_rule(claim, result)))]
pub fn trigger_command_stage<G, T, R>(
    claim: Result<(G, Result<T, R>), R>,
) -> TriggerCommandStage<G, T, R> {
    match claim {
        Err(response) => TriggerCommandStage::ReturnResponse(response),
        Ok((guard, Err(error))) => TriggerCommandStage::RetainBodyRefusal(guard, error),
        Ok((guard, Ok(body))) => TriggerCommandStage::Execute(guard, body),
    }
}

/// Select the existing capability required by the publisher boundary.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trigger_publisher_capability_rule(result)))]
pub fn trigger_publisher_capability() -> Capability {
    Capability::PublishTriggers
}

/// Use the decoded placement filter and refuse a malformed query.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trigger_placement_filter_rule(query, result)))]
pub fn trigger_placement_filter<E>(query: Result<bool, E>) -> Option<bool> {
    match query {
        Ok(include_retired) => Some(include_retired),
        Err(_) => None,
    }
}
