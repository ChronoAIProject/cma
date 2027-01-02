verus! {

pub open spec fn restart_pin_entry_rule<P>(
    kind: MajorOpKind, phase: OpExecPhase, writer: u64, requested: u64,
    agent: &str, slot: &str, attachment: &str, original: Option<&P>, selected: Option<&P>,
) -> bool {
    let eligible = kind is RestartAgent && phase is Executing && writer == requested
        && agent@ == slot@ && attachment@ == slot@;
    &&& (selected is Some) == (eligible && original is Some)
    &&& (selected is Some ==> selected->0 == original->0)
}

pub open spec fn same_restart_pin_runtime(
    left: RestartPinRuntime<'_>, right: RestartPinRuntime<'_>,
) -> bool {
    (left.sandbox@, left.generation, left.home@, left.boot@)
        == (right.sandbox@, right.generation, right.home@, right.boot@)
}

pub open spec fn restart_pin_runtime_rule(
    left: RestartPinRuntime<'_>, right: RestartPinRuntime<'_>, equal: bool,
) -> bool {
    equal == same_restart_pin_runtime(left, right)
}

pub open spec fn restart_pin_provenance_rule(
    left: RestartPinProvenance<'_>, right: RestartPinProvenance<'_>, equal: bool,
) -> bool {
    equal == ({
        &&& left.originating_fence == right.originating_fence
        &&& same_restart_pin_runtime(left.runtime, right.runtime)
        &&& (left.workspace is Some) == (right.workspace is Some)
        &&& (left.workspace is Some && right.workspace is Some ==> left.workspace->0@ == right.workspace->0@)
    })
}

}
