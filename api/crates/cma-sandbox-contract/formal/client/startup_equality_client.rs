use cma_sandbox_contract::error::startup_equality::{
    same_startup_evidence, startup_evidence_equality_rule, startup_probe_answer_unique,
};
use cma_sandbox_contract::error::RuntimeStartupFailureClass;
use vstd::prelude::*;

verus! {

pub fn check_startup_evidence_equality() {
    use RuntimeStartupFailureClass::{OutOfMemory, Terminated};

    let different_probe = same_startup_evidence(
        OutOfMemory,
        OutOfMemory,
        3,
        3,
        || -> (equal: bool) ensures !equal { false },
    );
    assert(!different_probe); // checks startup_evidence_equality_rule with startup_equality_client::check_startup_evidence_equality in boundary::errors::startup_failure_equality_checks_the_original_probe
    let different_class = same_startup_evidence(
        OutOfMemory,
        Terminated,
        3,
        3,
        || -> (equal: bool) ensures equal { true },
    );
    assert(!different_class);
    let different_count = same_startup_evidence(
        Terminated,
        Terminated,
        3,
        4,
        || -> (equal: bool) ensures equal { true },
    );
    assert(!different_count);
}

proof fn same_startup_evidence_has_one_answer<F: FnOnce() -> bool>(
    class: RuntimeStartupFailureClass,
    other_class: RuntimeStartupFailureClass,
    consecutive: u32,
    other_consecutive: u32,
    same_probe: F,
    one: bool,
    other: bool,
)
    requires
        class == other_class && consecutive == other_consecutive
            ==> same_probe.requires(()) && startup_probe_answer_unique(same_probe),
        startup_evidence_equality_rule(
            class, other_class, consecutive, other_consecutive, same_probe, one,
        ),
        startup_evidence_equality_rule(
            class, other_class, consecutive, other_consecutive, same_probe, other,
        ),
    ensures one == other,
{
}

}
