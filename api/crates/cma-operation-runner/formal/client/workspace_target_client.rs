use cma_operation_runner::workspace::target::{memory_workspace_pin_allowed, workspace_runtime_pin};

verus! {

pub fn check_workspace_runtime_pin() {
    let accepted = workspace_runtime_pin(Some(7), 7, Some("boot"));
    assert(accepted matches Some(pin) && pin.generation == 7 && pin.boot@ == "boot"@); // checks workspace_runtime_pin_result with check_workspace_runtime_pin in workspace_target::runtime_pin_requires_the_exact_positive_generation_and_nonempty_boot
    let empty_boot = workspace_runtime_pin(Some(7), 7, Some(""));
    assert(empty_boot is None);
    let prior_generation = workspace_runtime_pin(Some(6), 7, Some("boot"));
    assert(prior_generation is None);
}

pub fn check_memory_workspace_pin() {
    let expired = memory_workspace_pin_allowed(
        None,
        PublicationTarget { runtime: "runtime", generation: 7, boot: "boot", home: "home" },
        cma_sandbox_domain::lease::OpExecPhase::Executing,
        100, 100,
    );
    assert(!expired); // checks memory_workspace_pin_result with check_memory_workspace_pin in workspace_target::pin_refuses_deadline_equality_and_all_changed_recovery_targets
    let retained = memory_workspace_pin_allowed(
        Some(PublicationTarget { runtime: "runtime", generation: 7, boot: "boot", home: "home" }),
        PublicationTarget { runtime: "runtime", generation: 7, boot: "boot", home: "home" },
        cma_sandbox_domain::lease::OpExecPhase::FencingRollback,
        100, 100,
    );
    assert(retained);
    let changed = memory_workspace_pin_allowed(
        Some(PublicationTarget { runtime: "runtime", generation: 7, boot: "different", home: "home" }),
        PublicationTarget { runtime: "runtime", generation: 7, boot: "boot", home: "home" },
        cma_sandbox_domain::lease::OpExecPhase::Executing,
        99, 100,
    );
    assert(!changed);
}

}
