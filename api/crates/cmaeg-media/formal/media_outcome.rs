#[path = "../src/media/transform/outcome.rs"]
mod outcome;

use outcome::{classify, ClassifyInput, CpuLimitSample, Exit, TransformOutcome};
use vstd::prelude::*;

verus! {

fn checks_cpu_limit_boundary(profile_seconds: u64) {
    let input = ClassifyInput {
        deadline_killed: false,
        watchdog_killed: false,
        overflow_killed: false,
        exit: Exit::Signal(9),
        cpu_limit: Some(CpuLimitSample { hard_seconds: 20, profile_seconds }),
        output_valid: true,
    };
    let result = classify(&input);
    assert((result == TransformOutcome::CpuLimit) == (profile_seconds >= 20));
    assert((result == TransformOutcome::Killed) == (profile_seconds < 20));

    let at_limit = ClassifyInput {
        cpu_limit: Some(CpuLimitSample { hard_seconds: 20, profile_seconds: 20 }),
        ..input
    };
    let result = classify(&at_limit);
    assert(result == TransformOutcome::CpuLimit);

    let below_limit = ClassifyInput {
        cpu_limit: Some(CpuLimitSample { hard_seconds: 20, profile_seconds: 19 }),
        ..input
    };
    let result = classify(&below_limit);
    assert(result == TransformOutcome::Killed);

    let missing = ClassifyInput { cpu_limit: None, ..input };
    let result = classify(&missing);
    assert(result == TransformOutcome::Killed);

    let normal = ClassifyInput { exit: Exit::Code(0), ..at_limit };
    let result = classify(&normal);
    assert(result == TransformOutcome::Ok);

    let ffmpeg_exit = ClassifyInput { exit: Exit::Code(255), ..at_limit };
    let result = classify(&ffmpeg_exit);
    assert(result == TransformOutcome::ExitNonzero);

    let watchdog = ClassifyInput { watchdog_killed: true, ..at_limit };
    let result = classify(&watchdog);
    assert(result == TransformOutcome::ResourceLimit);

    let deadline = ClassifyInput { deadline_killed: true, ..watchdog };
    let result = classify(&deadline);
    assert(result == TransformOutcome::Timeout);
}

fn main() {}

}
