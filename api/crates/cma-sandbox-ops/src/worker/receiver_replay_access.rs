//! Borrow only the permit carried by the matching provider replay.

use cma_core_store::sandbox_transactions::image_update_permit::ImageUpdateEffect;

use super::receiver_provider_replay::ProviderReplay;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_replay_access_spec.rs");

// Rule — Only a Pause receipt lends the exact Suspend permit.
#[cfg_attr(verus_keep_ghost, verus_spec(permit => ensures pause_replay_permit_rule(replay, permit)))]
pub fn pause_replay_permit<Transition, Image>(
    replay: &ProviderReplay<Transition, Image>,
) -> Option<&Transition> {
    match replay {
        ProviderReplay::Pause(permit) => Some(permit),
        _ => None,
    }
}

// Rule — Only a Revive receipt lends the exact Resume permit.
#[cfg_attr(verus_keep_ghost, verus_spec(permit => ensures revive_replay_permit_rule(replay, permit)))]
pub fn revive_replay_permit<Transition, Image>(
    replay: &ProviderReplay<Transition, Image>,
) -> Option<&Transition> {
    match replay {
        ProviderReplay::Revive(permit) => Some(permit),
        _ => None,
    }
}

// Rule — A stored image replay lends its exact permit only for the requested typed effect.
#[cfg_attr(verus_keep_ghost, verus_spec(permit => ensures image_replay_permit_rule(replay, effect, permit)))]
pub fn image_replay_permit<Transition, Image>(
    replay: &ProviderReplay<Transition, Image>,
    effect: ImageUpdateEffect,
) -> Option<&Image> {
    match replay {
        ProviderReplay::ImageUpdate(kind, permit) if *kind as u8 == effect as u8 => Some(permit),
        _ => None,
    }
}
