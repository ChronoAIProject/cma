use crate::enforcement::{lowercase_hex, same_bytes};
use crate::filesystem_rules::{path_window, PathPart};

verus! {

pub open spec fn slot_branch_marker_rule(operation: &str, marker: SlotBranchMarker<'_>) -> bool {
    &&& marker.prefix@ == "CMA slot "@
    &&& marker.operation@ == operation@
}

pub open spec fn slot_worktree_name_rule(workspace: &[u8], name: &[u8], expected_workspace: &[u8], expected_name: &[u8], matches: bool) -> bool {
    matches <==> (same_bytes(workspace@, expected_workspace@) && same_bytes(name@, expected_name@))
}

pub open spec fn slot_worktree_evidence_rule(previous: Option<bool>, operation: &[u8], expected: &[u8], found: Result<bool, ()>) -> bool {
    &&& (found is Err) <==> previous is Some
    &&& found matches Ok(matches) ==> (matches <==> same_bytes(operation@, expected@))
}

pub open spec fn slot_stop_scope_rule(scope: AgentStopScope, allow: bool) -> bool {
    allow <==> (scope is AgentSlot || scope is Workspace)
}

pub open spec fn slot_restart_effects_rule<O, S, L>(dormant: bool, slot: S, operation: O, launch: L, plan: [AgentRestartEffect<O, S, L>; 2]) -> bool {
    &&& dormant ==> plan@[0] == AgentRestartEffect::Stop(slot) && plan@[1] == AgentRestartEffect::Reopen(operation, launch)
    &&& !dormant ==> plan@[0] == AgentRestartEffect::Reopen(operation, launch) && plan@[1] is Done
}

pub open spec fn slot_writer_view_rule(current: Option<SlotWriterView<'_>>, boot: &str, operation: &[u8], owns: bool) -> bool {
    owns <==> (current matches Some(writer) && writer.boot@ == boot@ && same_bytes(writer.operation@, operation@))
}

pub open spec fn slot_writer_plan_rule(preclaimed: bool, current: Option<SlotWriterView<'_>>, boot: &str, operation: &[u8], plan: SlotWriterPlan<'_>) -> bool {
    let matching = slot_writer_view_rule(current, boot, operation, true);
    &&& (plan is Proceed) <==> ((preclaimed && matching) || (!preclaimed && current is None))
    &&& (plan is Refuse) <==> (preclaimed && !matching)
    &&& (plan is AuditPriorBoot) <==> (!preclaimed && current is Some)
    &&& plan matches SlotWriterPlan::AuditPriorBoot(prior) ==> current matches Some(writer) && prior@ == writer.boot@
}

pub open spec fn slot_early_writer_rule<T>(retained: &Option<T>, allow: bool) -> bool {
    allow <==> retained is None
}

pub open spec fn slot_spawn_releases_writer_rule(raw_error: Option<i32>, clear: bool) -> bool {
    clear <==> raw_error is Some
}

pub open spec fn slot_spawn_directory_rule<T>(worktree_published: bool, worktree: T, home: T, directory: T) -> bool {
    &&& worktree_published ==> directory == worktree
    &&& !worktree_published ==> directory == home
}

pub open spec fn slot_spawn_custody_rule<G, C, E>(observed: Option<Result<G, E>>, cgroup: C, custody: SlotSpawnCustody<G, C>) -> bool {
    &&& (custody is Verified) <==> (observed matches Some(result) && result is Ok)
    &&& custody matches SlotSpawnCustody::Verified(group) ==> observed == Some(Ok(group))
    &&& custody matches SlotSpawnCustody::Unconfirmed(current) ==> current == cgroup
}

pub open spec fn slot_launch_environment_rule<H, B>(home: H, browser: B, plan: SlotLaunchEnvironment<H, B>) -> bool {
    &&& plan.home.0@ == "HOME"@
    &&& plan.home.1 == home
    &&& plan.browser.0@ == "CMA_BROWSER_SOCKET"@
    &&& plan.browser.1 == browser
}

pub open spec fn slot_stop_receipt_rule<O, S>(operation: O, slot: S, receipt: SlotStopReceipt<O, S>) -> bool {
    &&& receipt.operation == operation
    &&& receipt.slot == slot
    &&& receipt.live_processes == 0
}

pub open spec fn slot_receipt_operation_rule(bound: Option<&[u8]>, offered: &[u8], owns: bool) -> bool {
    owns <==> (bound matches Some(operation) && same_bytes(operation@, offered@))
}

pub open spec fn slot_incarnation_rule(value: &[u8], valid: bool) -> bool {
    valid <==> lowercase_hex(value@, 64)
}

pub open spec fn slot_receipt_resources_rule(
    observed: Option<SlotReceiptResources<'_>>, expected: SlotReceiptResources<'_>, matched: bool,
) -> bool {
    matched <==> (observed matches Some(current)
        && same_bytes(current.slot@, expected.slot@)
        && same_bytes(current.worktree@, expected.worktree@)
        && same_bytes(current.branch@, expected.branch@)
        && same_bytes(current.base@, expected.base@)
        && same_bytes(current.home@, expected.home@))
}

pub open spec fn slot_registration_fallback_rule<T>(
    expected: &Option<T>, observed: &Option<T>, selected: Option<&T>,
) -> bool {
    &&& (selected is Some) <==> (expected is None && observed is Some)
    &&& selected matches Some(value) ==> observed == Some(*value)
}

pub open spec fn slot_preparation_cleanup_rule<T>(
    preclaimed: bool, retained: T, binding: Option<T>,
) -> bool {
    binding == (if preclaimed { Some(retained) } else { None })
}

pub open spec fn slot_registration_path_rule(
    observed: Option<&[PathPart<'_>]>, expected: &[PathPart<'_>], matched: bool,
) -> bool {
    matched <==> (observed matches Some(current) && current@.len() == expected@.len()
        && path_window(current@, 0, expected@, 0, expected@.len() as int))
}

}
