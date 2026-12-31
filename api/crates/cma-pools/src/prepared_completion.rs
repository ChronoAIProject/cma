//! Choose the durable transition before the worker can schedule another effect.

#[derive(Clone, Copy)]
pub enum PreparedCompletionState {
    Preparing,
    Bootstrapping,
    Ready,
    Claimed,
    Retiring,
    Retired,
}

pub enum PreparedFailureKind {
    RuntimeStartupHold,
    Unavailable,
    NativeClaimNotReady,
    Other,
}

pub enum PreparedCompletion<T> {
    Publish { value: T, after_seconds: u64 },
    Retry { after_seconds: u64 },
    Retire { after_seconds: u64 },
}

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
        Err(RuntimeStartupHold | Unavailable | NativeClaimNotReady)
            if matches!(original, Preparing | Bootstrapping) =>
        {
            Retry { after_seconds: 5 }
        }
        Err(_) => Retire { after_seconds: 30 },
    }
}
