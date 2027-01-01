use cma_ops::archive_command_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_archive_command_selected() {
    let selected = archive_command_selected(Some("--retirement-archive"));
    let foreign = archive_command_selected(Some("--retirement-archive-next"));
    let absent = archive_command_selected(None);
    assert(selected && !foreign && !absent); // checks archive_command_selected_rule as archive_command_selected_rule with archive_command_client::check_archive_command_selected in archive_command_boundary::command_admission_preserves_routes_and_read_limits
}

pub fn check_archive_command_invocation(arguments: &[String])
    requires arguments@.len() == 3, arguments@[0]@ == "--retirement-archive"@, arguments@[1]@ == "complete"@
{
    let invocation = archive_command_invocation(arguments);
    assert((&invocation) matches Some(plan) && plan.command is Complete && plan.max_file_bytes == 1048576 && plan.configuration_file@ == arguments@[2]@); // checks archive_command_invocation_rule as archive_command_invocation_rule with archive_command_client::check_archive_command_invocation in archive_command_boundary::command_admission_preserves_routes_and_read_limits
}

pub fn check_archive_command_enabled() {
    let inspect = archive_command_enabled(&ArchiveCommand::Inspect, false);
    let dry = archive_command_enabled(&ArchiveCommand::DryRun, false);
    let apply = archive_command_enabled(&ArchiveCommand::Complete, false);
    let readback = archive_command_enabled(&ArchiveCommand::Readback, false);
    assert(inspect && dry && !apply && !readback); // checks archive_command_enabled_rule as archive_command_enabled_rule with archive_command_client::check_archive_command_enabled in archive_command_boundary::command_admission_preserves_routes_and_read_limits
}

pub fn check_archive_command_read_custody() {
    let reader = archive_command_read_custody(Some(23u64), false);
    let writer = archive_command_read_custody(Some(23u64), true);
    let absent = archive_command_read_custody::<u64>(None, false);
    assert(reader == Some(23u64) && writer is None && absent is None); // checks archive_command_read_custody_rule as archive_command_read_custody_rule with archive_command_client::check_archive_command_read_custody in archive_command_boundary::command_custody_and_readback_preserve_exact_operands
}

pub fn check_archive_command_path_shape() {
    let absolute = archive_command_path_shape(true, false);
    let parent = archive_command_path_shape(true, true);
    let relative = archive_command_path_shape(false, false);
    assert(absolute && !parent && !relative); // checks archive_command_path_shape_rule as archive_command_path_shape_rule with archive_command_client::check_archive_command_path_shape in archive_command_boundary::command_paths_refuse_parent_and_source_overlap
}

pub fn check_archive_command_path_disjoint(under_root: &[bool], index: usize)
    requires index < under_root@.len(), under_root@[index as int]
{
    let selected = archive_command_path_disjoint(under_root);
    assert(!selected); // checks archive_command_path_disjoint_rule as archive_command_path_disjoint_rule with archive_command_client::check_archive_command_path_disjoint in archive_command_boundary::command_paths_refuse_parent_and_source_overlap
}

pub fn check_archive_command_verification_binding() {
    let readback = ArchiveObjectIdentity { key: "manifest", generation: "2", sha256: "digest", bytes: 19 };
    let retained = ArchiveObjectIdentity { key: "manifest", generation: "3", sha256: "digest", bytes: 19 };
    let accepted = archive_command_verification_binding(1, "operation", "operation", readback, retained);
    assert(!accepted); // checks archive_command_verification_binding_rule as archive_command_verification_binding_rule with archive_command_client::check_archive_command_verification_binding in archive_command_boundary::command_binds_the_verification_to_the_entire_receipt
}

pub fn check_archive_command_verification_digests() {
    let exact = archive_command_verification_digests("policy", "policy", true);
    let stale = archive_command_verification_digests("changed", "policy", true);
    let invalid = archive_command_verification_digests("policy", "policy", false);
    assert(exact && !stale && !invalid); // checks archive_command_verification_digests_rule as archive_command_verification_digests_rule with archive_command_client::check_archive_command_verification_digests in archive_command_boundary::command_binds_the_verification_to_the_entire_receipt
}

pub fn check_archive_command_readback_operands() {
    let exact = archive_command_readback_operands(Some(3u8), Some(7u8));
    let missing_manifest = archive_command_readback_operands::<u8, u8>(None, Some(7u8));
    let missing_directory = archive_command_readback_operands::<u8, u8>(Some(3u8), None);
    assert(exact == Some((3u8, 7u8)) && missing_manifest is None && missing_directory is None); // checks archive_command_readback_operands_rule as archive_command_readback_operands_rule with archive_command_client::check_archive_command_readback_operands in archive_command_boundary::command_custody_and_readback_preserve_exact_operands
}

pub fn check_archive_command_completion_plan() {
    let pending = archive_command_completion_plan(true, "manifest", "custody", "verification");
    let settled = archive_command_completion_plan(false, "manifest", "custody", "verification");
    assert(pending.verify_current && !settled.verify_current && pending.receipt.manifest_sha256@ == "manifest"@ && pending.receipt.custody_sha256@ == "custody"@ && pending.receipt.verification_sha256@ == "verification"@); // checks archive_command_completion_plan_rule as archive_command_completion_plan_rule with archive_command_client::check_archive_command_completion_plan in archive_command_boundary::command_retains_receipt_order_and_rechecks_pending_custody
}

}
