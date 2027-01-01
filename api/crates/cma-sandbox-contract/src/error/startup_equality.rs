use super::RuntimeStartupFailureClass;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_equality_spec.rs");

// Rule — Compare the complete probe only after the observed startup class and count agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires class == other_class && consecutive == other_consecutive
        ==> same_probe.requires(()) && startup_probe_answer_unique(same_probe),
    ensures startup_evidence_equality_rule(
        class, other_class, consecutive, other_consecutive, same_probe, result,
    ),
))]
pub fn same_startup_evidence(
    class: RuntimeStartupFailureClass,
    other_class: RuntimeStartupFailureClass,
    consecutive: u32,
    other_consecutive: u32,
    same_probe: impl FnOnce() -> bool,
) -> bool {
    use RuntimeStartupFailureClass::{ExitedBeforeServing, OutOfMemory, Terminated};

    match (class, other_class) {
        (ExitedBeforeServing, ExitedBeforeServing)
        | (OutOfMemory, OutOfMemory)
        | (Terminated, Terminated) => consecutive == other_consecutive && same_probe(),
        _ => false,
    }
}
