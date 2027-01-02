//! Decode raw Bootstrap Home, execution and credential inputs in their original order.

use cma_sandbox_domain::bootstrap_inputs::provisioning_execution_valid;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provision_bootstrap_inputs_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BootstrapHomeObservation<H, A, T, V, E> {
    Home(Option<H>),
    Validated(H, Result<(), V>),
    Attachment(Option<A>),
    Identity(Result<T, E>),
    Target(T, Result<(), E>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BootstrapHomeAction<H, A, T, E> {
    Validate(H),
    ReadAttachment(H),
    BuildTarget(A),
    ValidateTarget(T),
    InvalidAuthority,
    Refuse(E),
    Ready(T),
}

/// Rule — Validate the exact Home before using its attachment and preserve the original target validation result.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_bootstrap_home_result(observation, action)))]
pub fn provision_bootstrap_home<H, A, T, V, E>(
    observation: BootstrapHomeObservation<H, A, T, V, E>,
) -> BootstrapHomeAction<H, A, T, E> {
    use BootstrapHomeAction as Action;
    use BootstrapHomeObservation as Observation;
    match observation {
        Observation::Home(Some(home)) => Action::Validate(home),
        Observation::Validated(home, Ok(())) => Action::ReadAttachment(home),
        Observation::Attachment(Some(attachment)) => Action::BuildTarget(attachment),
        Observation::Identity(Ok(target)) => Action::ValidateTarget(target),
        Observation::Identity(Err(error)) => Action::Refuse(error),
        Observation::Target(target, Ok(())) => Action::Ready(target),
        Observation::Target(_, Err(error)) => Action::Refuse(error),
        Observation::Home(None)
        | Observation::Validated(_, Err(_))
        | Observation::Attachment(None) => Action::InvalidAuthority,
    }
}

/// Rule — Forward the full admitted execution only when its original bounds are valid.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provision_bootstrap_execution_result(execution, result)))]
pub fn provision_bootstrap_execution(
    execution: Option<(u64, u64, u32)>,
) -> Option<(u64, u64, u32)> {
    match execution {
        Some((command, total, depth)) if provisioning_execution_valid(command, total, depth) => {
            execution
        }
        _ => None,
    }
}

/// Rule — Preserve the original epoch second and use epoch zero after a pre-epoch clock result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provision_bootstrap_clock_result(sample, result)))]
pub fn provision_bootstrap_clock<E>(sample: Result<u64, E>) -> u64 {
    match sample {
        Ok(seconds) => seconds,
        Err(_) => 0,
    }
}

/// Rule — Only a successful digest provides the expected Bootstrap grant fingerprint.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provision_bootstrap_fingerprint_result(observed, result)))]
pub fn provision_bootstrap_fingerprint<T, E>(observed: Result<T, E>) -> Option<T> {
    match observed {
        Ok(digest) => Some(digest),
        Err(_) => None,
    }
}
