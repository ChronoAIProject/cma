use cma_operation_runner::workspace::displacement::*;
use vstd::prelude::*;

verus! {

pub fn check_workspace_displacement(
    pin: WorkspaceRuntimePin<'_>, successor: WorkspaceRuntimePin<'_>,
)
    requires !same_workspace_runtime_rule(pin, successor, true),
{
    let unproved = workspace_displacement(Some(pin), Some(successor), None);
    assert(unproved is WaitForStop); // checks workspace_displacement_rule with workspace_displacement_client::check_workspace_displacement in workspace_displacement::displaced_create_uses_only_the_exact_old_runtime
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

}
