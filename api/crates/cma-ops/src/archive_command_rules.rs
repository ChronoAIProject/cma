//! Invocation and verification receipt admission for the retirement archive command.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("archive_command_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ArchiveCommand {
    Inspect,
    DryRun,
    Complete,
    Readback,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ArchiveInvocation<'a> {
    pub command: ArchiveCommand,
    pub configuration_file: &'a str,
    pub max_file_bytes: usize,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ArchiveObjectIdentity<'a> {
    pub key: &'a str,
    pub generation: &'a str,
    pub sha256: &'a str,
    pub bytes: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures archive_command_selected_rule(first, selected)))]
pub fn archive_command_selected(first: Option<&str>) -> bool {
    match first {
        Some(flag) => flag == "--retirement-archive",
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(invocation => ensures archive_command_invocation_rule(arguments@, invocation)))]
pub fn archive_command_invocation(arguments: &[String]) -> Option<ArchiveInvocation<'_>> {
    if arguments.len() != 3 || !archive_command_selected(Some(arguments[0].as_str())) {
        return None;
    }
    let name = arguments[1].as_str();
    let command = if name == "inspect" {
        ArchiveCommand::Inspect
    } else if name == "dry-run" {
        ArchiveCommand::DryRun
    } else if name == "complete" {
        ArchiveCommand::Complete
    } else if name == "readback" {
        ArchiveCommand::Readback
    } else {
        return None;
    };
    Some(ArchiveInvocation {
        command,
        configuration_file: arguments[2].as_str(),
        max_file_bytes: 1024 * 1024,
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures archive_command_enabled_rule(command, enabled, allowed)))]
pub fn archive_command_enabled(command: &ArchiveCommand, enabled: bool) -> bool {
    enabled || matches!(command, ArchiveCommand::Inspect | ArchiveCommand::DryRun)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures archive_command_read_custody_rule(configuration, has_writer_token, allowed)))]
pub fn archive_command_read_custody<Config>(
    configuration: Option<Config>,
    has_writer_token: bool,
) -> Option<Config> {
    if has_writer_token {
        None
    } else {
        configuration
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures archive_command_path_shape_rule(absolute, has_parent, allowed)))]
pub fn archive_command_path_shape(absolute: bool, has_parent: bool) -> bool {
    absolute && !has_parent
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures archive_command_path_disjoint_rule(under_root@, allowed)))]
pub fn archive_command_path_disjoint(under_root: &[bool]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= under_root.len(),
            forall|i: int| 0 <= i < index ==> !#[trigger] under_root@[i],
        decreases under_root.len() - index
    ))]
    while index < under_root.len() {
        if under_root[index] {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(agrees => ensures archive_command_verification_binding_rule(format, operation, expected_operation, manifest, expected_manifest, agrees)))]
pub fn archive_command_verification_binding(
    format: u32,
    operation: &str,
    expected_operation: &str,
    manifest: ArchiveObjectIdentity<'_>,
    expected_manifest: ArchiveObjectIdentity<'_>,
) -> bool {
    format == 1
        && operation == expected_operation
        && manifest.key == expected_manifest.key
        && manifest.generation == expected_manifest.generation
        && manifest.sha256 == expected_manifest.sha256
        && manifest.bytes == expected_manifest.bytes
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures archive_command_verification_digests_rule(observed_policy, retained_policy, valid_restore, allowed)))]
pub fn archive_command_verification_digests(
    observed_policy: &str,
    retained_policy: &str,
    valid_restore: bool,
) -> bool {
    observed_policy == retained_policy && valid_restore
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ArchiveCompletionReceipt<'a> {
    pub manifest_sha256: &'a str,
    pub custody_sha256: &'a str,
    pub verification_sha256: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(operands => ensures archive_command_readback_operands_rule(manifest, directory, operands)))]
pub fn archive_command_readback_operands<Receipt, Directory>(
    manifest: Option<Receipt>,
    directory: Option<Directory>,
) -> Option<(Receipt, Directory)> {
    match (manifest, directory) {
        (Some(manifest), Some(directory)) => Some((manifest, directory)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ArchiveCompletionPlan<'a> {
    pub verify_current: bool,
    pub receipt: ArchiveCompletionReceipt<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures archive_command_completion_plan_rule(pending, manifest, custody, verification, plan)))]
pub fn archive_command_completion_plan<'a>(
    pending: bool,
    manifest: &'a str,
    custody: &'a str,
    verification: &'a str,
) -> ArchiveCompletionPlan<'a> {
    ArchiveCompletionPlan {
        verify_current: pending,
        receipt: ArchiveCompletionReceipt {
            manifest_sha256: manifest,
            custody_sha256: custody,
            verification_sha256: verification,
        },
    }
}
