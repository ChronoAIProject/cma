//! Validate original persisted Home allocation policy and lineage in their established order.

use crate::home_volume::{identifier, HomeVolumeMode, HomeVolumeScope};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_volume_validation_spec.rs");

/// Rule — An allocation policy has the original capacity bounds and a template only in the legacy layout.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_volume_policy_valid_result(capacity, storage, mode, template, generation, result)))]
pub fn home_volume_policy_valid(
    capacity: u32,
    storage: &str,
    mode: HomeVolumeMode,
    template: &str,
    generation: &str,
) -> bool {
    if capacity < 1 || capacity > 1_024 || !identifier(storage) {
        return false;
    }
    match mode {
        HomeVolumeMode::LegacySnapshot => identifier(template) && identifier(generation),
        HomeVolumeMode::NativeVctEmptyV1 | HomeVolumeMode::NativeVctFullHomeV2 => {
            template.is_empty() && generation.is_empty()
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeRequestObservation<'a, E> {
    Policy(Result<(), E>, Option<&'a HomeVolumeScope>),
    Scope(Result<(), E>),
    Identity { volume: &'a str, sandbox: &'a str },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeRequestAction<'a, E> {
    ValidateScope(&'a HomeVolumeScope),
    ValidateIdentity,
    Refuse(E),
    InvalidIdentity,
    Ready,
}

/// Rule — A Home request validates policy, then the original optional scope, then lineage, preserving the first error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_volume_request_result(observed, result)))]
pub fn home_volume_request<E>(observed: HomeRequestObservation<'_, E>) -> HomeRequestAction<'_, E> {
    use HomeRequestAction as Action;
    use HomeRequestObservation as Observation;
    match observed {
        Observation::Policy(Err(error), _) | Observation::Scope(Err(error)) => {
            Action::Refuse(error)
        }
        Observation::Policy(Ok(()), Some(scope)) => Action::ValidateScope(scope),
        Observation::Policy(Ok(()), None) | Observation::Scope(Ok(())) => Action::ValidateIdentity,
        Observation::Identity { volume, sandbox } if identifier(volume) && identifier(sandbox) => {
            Action::Ready
        }
        Observation::Identity { .. } => Action::InvalidIdentity,
    }
}
