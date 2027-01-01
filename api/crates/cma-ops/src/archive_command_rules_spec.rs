verus! {

pub open spec fn archive_command_selected_rule(first: Option<&str>, selected: bool) -> bool {
    selected == (first matches Some(flag) && flag@ == "--retirement-archive"@)
}

pub open spec fn archive_command_name_rule(raw: Seq<char>, command: ArchiveCommand) -> bool {
    match command {
        ArchiveCommand::Inspect => raw == "inspect"@,
        ArchiveCommand::DryRun => raw == "dry-run"@,
        ArchiveCommand::Complete => raw == "complete"@,
        ArchiveCommand::Readback => raw == "readback"@,
    }
}

pub open spec fn archive_command_invocation_rule(arguments: Seq<String>, invocation: Option<ArchiveInvocation<'_>>) -> bool {
    match invocation {
        Some(invocation) => arguments.len() == 3 && arguments[0]@ == "--retirement-archive"@
            && archive_command_name_rule(arguments[1]@, invocation.command)
            && invocation.configuration_file@ == arguments[2]@ && invocation.max_file_bytes == 1024 * 1024,
        None => arguments.len() != 3 || arguments[0]@ != "--retirement-archive"@
            || !(arguments[1]@ == "inspect"@ || arguments[1]@ == "dry-run"@
                || arguments[1]@ == "complete"@ || arguments[1]@ == "readback"@),
    }
}

pub open spec fn archive_command_enabled_rule(command: &ArchiveCommand, enabled: bool, allowed: bool) -> bool {
    allowed == (enabled || command is Inspect || command is DryRun)
}

pub open spec fn archive_command_read_custody_rule<Config>(
    configuration: Option<Config>,
    has_writer_token: bool,
    allowed: Option<Config>,
) -> bool {
    if has_writer_token { allowed is None } else { allowed == configuration }
}

pub open spec fn archive_command_path_shape_rule(absolute: bool, has_parent: bool, allowed: bool) -> bool {
    allowed == (absolute && !has_parent)
}

pub open spec fn archive_command_path_disjoint_rule(under_root: Seq<bool>, allowed: bool) -> bool {
    allowed == (forall|i: int| 0 <= i < under_root.len() ==> !#[trigger] under_root[i])
}

pub open spec fn archive_command_verification_binding_rule(
    format: u32,
    operation: &str,
    expected_operation: &str,
    manifest: ArchiveObjectIdentity<'_>,
    expected_manifest: ArchiveObjectIdentity<'_>,
    agrees: bool,
) -> bool {
    agrees == (format == 1 && operation@ == expected_operation@
        && manifest.key@ == expected_manifest.key@
        && manifest.generation@ == expected_manifest.generation@
        && manifest.sha256@ == expected_manifest.sha256@
        && manifest.bytes == expected_manifest.bytes)
}

pub open spec fn archive_command_verification_digests_rule(observed_policy: &str, retained_policy: &str, valid_restore: bool, allowed: bool) -> bool {
    allowed == (observed_policy@ == retained_policy@ && valid_restore)
}

pub open spec fn archive_command_readback_operands_rule<Receipt, Directory>(
    manifest: Option<Receipt>,
    directory: Option<Directory>,
    operands: Option<(Receipt, Directory)>,
) -> bool {
    match operands {
        Some((kept_manifest, kept_directory)) => manifest == Some(kept_manifest) && directory == Some(kept_directory),
        None => manifest is None || directory is None,
    }
}

pub open spec fn archive_command_completion_plan_rule(
    pending: bool,
    manifest: &str,
    custody: &str,
    verification: &str,
    plan: ArchiveCompletionPlan<'_>,
) -> bool {
    plan.verify_current == pending
        && plan.receipt.manifest_sha256@ == manifest@
        && plan.receipt.custody_sha256@ == custody@
        && plan.receipt.verification_sha256@ == verification@
}
}
