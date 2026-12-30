#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("prepared_pass_spec.rs");

/// Why one PreparedBuffer pass ran.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparedPassCause {
    /// The worker's first pass.
    Startup,
    /// The low-frequency safety tick.
    SafetyTick,
    /// A committed prepared consumption handed to this member.
    Consumption,
    /// The pool reflector observed a change.
    Reflector,
    /// A lane release cutover on this member.
    Cutover,
    /// A relayed wake that carried no receipt.
    Relay,
}

impl PreparedPassCause {
    pub const ALL: [Self; 6] = [
        Self::Startup,
        Self::SafetyTick,
        Self::Consumption,
        Self::Reflector,
        Self::Cutover,
        Self::Relay,
    ];

    /// Stable telemetry label for the cause of a prepared-buffer pass.
    #[cfg_attr(verus_keep_ghost, verus_spec(tag => ensures prepared_pass_cause_tag(self, tag)))]
    pub fn as_str(self) -> &'static str {
        match self {
            PreparedPassCause::Startup => "startup",
            PreparedPassCause::SafetyTick => "safety_tick",
            PreparedPassCause::Consumption => "consumption",
            PreparedPassCause::Reflector => "reflector",
            PreparedPassCause::Cutover => "cutover",
            PreparedPassCause::Relay => "relay",
        }
    }
}

/// Rule — Keep the highest-priority cause, with an empty pending pass taking the incoming cause.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_pass_merge(prev, next, result)))]
pub fn merge_cause(prev: Option<PreparedPassCause>, next: PreparedPassCause) -> PreparedPassCause {
    use PreparedPassCause as C;

    let Some(prev) = prev else {
        return next;
    };

    match (prev, next) {
        (C::Consumption, _) | (_, C::Consumption) => C::Consumption,
        (C::Cutover, _) | (_, C::Cutover) => C::Cutover,
        (C::Startup, _) | (_, C::Startup) => C::Startup,
        (C::Relay, _) | (_, C::Relay) => C::Relay,
        (C::Reflector, _) | (_, C::Reflector) => C::Reflector,
        (_, C::SafetyTick) => C::SafetyTick,
    }
}
