// Decide whether an elapsed task still owns the pending wake slot.

#[cfg(verus_keep_ghost)]
include!("wake_completion_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedWakeCompletion {
    KeepPending,
    Consume,
    ConsumeAndRequest,
}

// Rule — Keep a missing or superseded timer. Consume the exact elapsed timer and request only when demand is still waiting.
#[cfg_attr(verus_keep_ghost, verus_spec(completion =>
    requires armed matches Some(current) ==> (same.requires((current, timer))
        && wake_identity_single_answer(same, (current, timer))),
    ensures retained_wake_completion_rule(armed, timer, waiting, same, completion)
))]
pub fn retained_wake_completion<T>(
    armed: Option<T>,
    timer: T,
    waiting: bool,
    same: impl FnOnce(T, T) -> bool,
) -> RetainedWakeCompletion {
    let Some(current) = armed else {
        return RetainedWakeCompletion::KeepPending;
    };
    match elapsed_connection_retry(same(current, timer), waiting) {
        None => RetainedWakeCompletion::KeepPending,
        Some(false) => RetainedWakeCompletion::Consume,
        Some(true) => RetainedWakeCompletion::ConsumeAndRequest,
    }
}
