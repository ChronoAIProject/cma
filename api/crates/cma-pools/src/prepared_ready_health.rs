//! Route refresh work to the installed Ready proof publisher.

use std::future::Future;
use std::sync::OnceLock;
use std::time::Duration;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_ready_health_spec.rs");

pub const READY_HEALTH_LEASE: Duration = Duration::from_secs(60);

// formal: core — Return the result of the once-only runner installation. | prepared_ready_health::health_runner_installed
pub fn install_prepared_ready_health<R>(slot: &OnceLock<R>, runner: R) -> bool {
    health_runner_installed(slot.set(runner))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures health_runner_installed_rule(stored, result)))]
pub fn health_runner_installed<R>(stored: Result<(), R>) -> bool {
    match stored {
        Ok(()) => true,
        Err(_) => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReadyHealthStep<T, E> {
    Run(T),
    Skip,
    ClaimFailed(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ready_health_step_rule(claim, result)))]
pub fn ready_health_step<T, E>(claim: Result<Option<T>, E>) -> ReadyHealthStep<T, E> {
    match claim {
        Ok(Some(claim)) => ReadyHealthStep::Run(claim),
        Ok(None) => ReadyHealthStep::Skip,
        Err(error) => ReadyHealthStep::ClaimFailed(error),
    }
}

pub enum ReadyHealthResult<C, P> {
    Quiet,
    ClaimFailed(C),
    PublicationFailed(P),
}

/// Run one refresh only if a configured runner and a claim are available.
// formal: core — Preserve the installed runner and dispatch only the checked refresh claim. | prepared_ready_health::ready_health_step
pub fn request_prepared_ready_health<'a, R, T, C, P, Claim, ClaimFuture, Publish, PublishFuture>(
    runner: Option<&'a R>,
    claim: Claim,
    publish: Publish,
) -> impl Future<Output = ReadyHealthResult<C, P>>
       + use<'a, R, T, C, P, Claim, ClaimFuture, Publish, PublishFuture>
where
    Claim: FnOnce() -> ClaimFuture,
    ClaimFuture: Future<Output = Result<Option<T>, C>>,
    Publish: FnOnce(&'a R, T) -> PublishFuture,
    PublishFuture: Future<Output = Result<(), P>>,
{
    let runner = ready_health_step::<_, std::convert::Infallible>(Ok(runner));
    async move {
        let runner = match runner {
            ReadyHealthStep::Run(runner) => runner,
            ReadyHealthStep::Skip => return ReadyHealthResult::Quiet,
            ReadyHealthStep::ClaimFailed(never) => match never {},
        };
        match ready_health_step(claim().await) {
            ReadyHealthStep::Run(claim) => match publish(runner, claim).await {
                Ok(()) => ReadyHealthResult::Quiet,
                Err(error) => ReadyHealthResult::PublicationFailed(error),
            },
            ReadyHealthStep::Skip => ReadyHealthResult::Quiet,
            ReadyHealthStep::ClaimFailed(error) => ReadyHealthResult::ClaimFailed(error),
        }
    }
}
