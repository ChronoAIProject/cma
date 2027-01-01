use cma_operation_runner::workspace::displacement::*;
use vstd::prelude::*;

verus! {

pub fn check_workspace_displacement(
    pin: WorkspaceRuntimePin<'_>, successor: WorkspaceRuntimePin<'_>,
)
    requires !same_workspace_runtime_rule(pin, successor, true),
{
    let unproved = workspace_displacement(Some(pin), Some(successor), None);
    assert(unproved is WaitForStop);
    let proved = workspace_displacement(Some(pin), Some(successor), Some(pin));
    assert(proved is SettleInterrupted); // checks workspace_displacement_rule with workspace_displacement_client::check_workspace_displacement in workspace_displacement::displaced_create_uses_only_the_exact_old_runtime
    let foreign = workspace_displacement(Some(pin), Some(successor), Some(successor));
    assert(foreign is WaitForStop);
    let live = workspace_displacement(Some(pin), Some(pin), None);
    assert(live is Continue);
    let initial = workspace_displacement(None, None, None);
    assert(initial is Continue);
    let stopped = workspace_displacement(Some(pin), None, Some(pin));
    assert(stopped is SettleInterrupted);
    let still_recorded = workspace_displacement(Some(pin), Some(pin), Some(pin));
    assert(still_recorded is Continue);
}

pub proof fn workspace_displacement_has_one_answer(
    pinned: Option<WorkspaceRuntimePin<'_>>,
    current: Option<WorkspaceRuntimePin<'_>>,
    stopped: Option<WorkspaceRuntimePin<'_>>,
    left: WorkspaceDisplacement, right: WorkspaceDisplacement,
)
    requires
        workspace_displacement_rule(pinned, current, stopped, left),
        workspace_displacement_rule(pinned, current, stopped, right),
    ensures left == right,
{
    match left {
        WorkspaceDisplacement::Continue => assert(right is Continue),
        WorkspaceDisplacement::WaitForStop => assert(right is WaitForStop),
        WorkspaceDisplacement::SettleInterrupted => assert(right is SettleInterrupted),
    }
}

pub fn check_workspace_resume_stop() {
    let waits = resume_needs_workspace_stop(true, true, false, true);
    assert(waits); // checks workspace_resume_stop_rule with workspace_displacement_client::check_workspace_resume_stop in workspace_displacement::only_missing_stop_for_a_pinned_runtime_loss_resume_defers
    let recorded = resume_needs_workspace_stop(true, true, true, true);
    assert(!recorded);
    let unpinned = resume_needs_workspace_stop(true, true, false, false);
    assert(!unpinned);
    let suspend = resume_needs_workspace_stop(false, true, false, true);
    assert(!suspend);
    let ordinary = resume_needs_workspace_stop(true, false, false, true);
    assert(!ordinary);
}

pub fn check_interruption_readback() {
    let receipt_only = interruption_readback(true, false);
    let aggregate_only = interruption_readback(false, true);
    let neither = interruption_readback(false, false);
    let exact = interruption_readback(true, true);
    assert(!receipt_only && !aggregate_only && !neither && exact); // checks interruption_readback_rule with workspace_displacement_client::check_interruption_readback in workspace_displacement::interruption_requires_the_exact_receipt_and_aggregate
}

}
