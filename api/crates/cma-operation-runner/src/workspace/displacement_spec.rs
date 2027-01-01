verus! {

pub open spec fn same_workspace_runtime_rule(
    expected: WorkspaceRuntimePin<'_>, observed: WorkspaceRuntimePin<'_>, result: bool,
) -> bool {
    result <==> (expected.sandbox_id@, expected.runtime_id@, expected.generation,
        expected.boot_id@, expected.home_identity@)
        == (observed.sandbox_id@, observed.runtime_id@, observed.generation,
            observed.boot_id@, observed.home_identity@)
}

pub open spec fn contains_pin(
    pinned: WorkspaceRuntimePin<'_>, observed: Option<WorkspaceRuntimePin<'_>>,
) -> bool {
    match observed {
        Some(runtime) => same_workspace_runtime_rule(pinned, runtime, true),
        None => false,
    }
}

pub open spec fn workspace_displacement_rule(
    pinned: Option<WorkspaceRuntimePin<'_>>,
    current: Option<WorkspaceRuntimePin<'_>>,
    stopped: Option<WorkspaceRuntimePin<'_>>,
    result: WorkspaceDisplacement,
) -> bool {
    match pinned {
        None => result is Continue,
        Some(pin) => {
            if contains_pin(pin, current) {
                result is Continue
            } else if contains_pin(pin, stopped) {
                result is SettleInterrupted
            } else {
                result is WaitForStop
            }
        }
    }
}

pub open spec fn workspace_resume_stop_rule(
    resume: bool, runtime_loss: bool, evidence: bool, pinned: bool, result: bool,
) -> bool {
    if evidence || !pinned || !runtime_loss || !resume { !result } else { result }
}

pub open spec fn interruption_readback_rule(receipt: bool, aggregate: bool, confirmed: bool) -> bool {
    if receipt && aggregate { confirmed } else { !confirmed }
}

}
