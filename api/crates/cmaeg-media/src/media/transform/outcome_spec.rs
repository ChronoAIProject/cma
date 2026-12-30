verus! {

pub open spec fn classified_outcome(input: ClassifyInput, outcome: TransformOutcome) -> bool {
    let no_wall_or_memory_kill = !input.deadline_killed && !input.watchdog_killed;
    let no_gateway_kill = no_wall_or_memory_kill && !input.overflow_killed;
    let cpu_limit_reached = match input.cpu_limit {
        Some(sample) => sample.hard_seconds <= sample.profile_seconds,
        None => false,
    };
    let sigkill = input.exit == Exit::Signal(SIGKILL);
    let sandbox_exit = input.exit == Exit::Code(SANDBOX_EXIT);
    let clean_exit = input.exit == Exit::Code(0);

    match outcome {
        TransformOutcome::Timeout => input.deadline_killed,
        TransformOutcome::ResourceLimit => !input.deadline_killed && input.watchdog_killed,
        TransformOutcome::OutputInvalid =>
            (no_wall_or_memory_kill && input.overflow_killed)
            || (no_gateway_kill && clean_exit && !input.output_valid),
        TransformOutcome::SandboxUnavailable => no_gateway_kill && sandbox_exit,
        TransformOutcome::CpuLimit => no_gateway_kill && sigkill && cpu_limit_reached,
        TransformOutcome::Killed => no_gateway_kill && sigkill && !cpu_limit_reached,
        TransformOutcome::ExitNonzero => no_gateway_kill && !sandbox_exit && !sigkill && !clean_exit,
        TransformOutcome::Ok => no_gateway_kill && clean_exit && input.output_valid,
    }
}

}
