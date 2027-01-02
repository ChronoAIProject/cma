//! Choose the durable transition before the worker can schedule another effect.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_completion_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PreparedCompletionState {
    Preparing,
    Bootstrapping,
    Ready,
    Claimed,
    Retiring,
    Retired,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreparedFailureKind {
    RuntimeStartupHold,
    Unavailable,
    NativeClaimNotReady,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreparedCompletion<T> {
    Publish { value: T, after_seconds: u64 },
    Retry { after_seconds: u64 },
    Retire { after_seconds: u64 },
}

// Rule — Publish every successful read, with a five-second delay for Ready and no delay otherwise. Retry startup holds, unavailability and a not-ready native claim after five seconds only from Preparing or Bootstrapping. Select Retiring with a thirty-second follow-up delay on any other failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_completion_rule(original, outcome, result)))]
pub fn complete_step<T>(
    original: PreparedCompletionState,
    outcome: Result<(PreparedCompletionState, T), PreparedFailureKind>,
) -> PreparedCompletion<T> {
    use PreparedCompletion::*;
    use PreparedCompletionState::*;
    use PreparedFailureKind::*;

    match outcome {
        Ok((Ready, value)) => Publish {
            value,
            after_seconds: 5,
        },
        Ok((_, value)) => Publish {
            value,
            after_seconds: 0,
        },
        // Readiness does not authorize retirement during initial preparation.
        Err(failure)
            if matches!(
                failure,
                RuntimeStartupHold | Unavailable | NativeClaimNotReady
            ) && matches!(original, Preparing | Bootstrapping) =>
        {
            Retry { after_seconds: 5 }
        }
        Err(_) => Retire { after_seconds: 30 },
    }
}
