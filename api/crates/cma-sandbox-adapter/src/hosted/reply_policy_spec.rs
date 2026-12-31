verus! {

pub open spec fn hosted_ledger_hold_pairs() -> Set<(Seq<char>, Seq<char>)> {
    set![
        ("mutation_ledger_storage_hold"@, "runtime mutation ledger storage requires verification"@),
        ("mutation_ledger_busy"@, "runtime mutation ledger worker capacity is exhausted"@),
        ("mutation_ledger_writer_held"@, "runtime mutation ledger has another writer"@),
        ("mutation_ledger_format_hold"@, "runtime mutation ledger format requires verification"@),
        ("mutation_ledger_import_held"@, "imported runtime mutation ledger requires reviewed release authority"@),
        ("mutation_authority_corrupt"@, "runtime mutation authority contains too many records"@),
        ("mutation_authority_corrupt"@, "mutation authority contains too many records"@),
        ("mutation_journal_corrupt"@, "runtime mutation journal contains too many entries"@),
    ]
}

pub open spec fn hosted_ledger_hold_rule(code: &str, detail: &str, held: bool) -> bool {
    held == hosted_ledger_hold_pairs().contains((code@, detail@))
}

pub open spec fn hosted_failure_skill_code(class: HostedFailureClass) -> Option<Seq<char>> {
    match class {
        HostedFailureClass::SkillModified => Some("agent_skill_upgrade_modified"@),
        HostedFailureClass::SkillPreviousUnavailable => Some("agent_skill_upgrade_previous_unavailable"@),
        HostedFailureClass::SkillRetentionFull => Some("agent_skill_upgrade_retention_full"@),
        HostedFailureClass::SkillRecoveryConflict => Some("agent_skill_upgrade_recovery_conflict"@),
        HostedFailureClass::SkillPreparationExhausted => Some("agent_skill_upgrade_preparation_exhausted"@),
        _ => None,
    }
}

pub open spec fn hosted_failure_class_rule(
    code: &str, detail: &str, retryable: bool, install_skill: bool, class: HostedFailureClass,
) -> bool {
    let skill = install_skill && set![
        "agent_skill_upgrade_modified"@,
        "agent_skill_upgrade_previous_unavailable"@,
        "agent_skill_upgrade_retention_full"@,
        "agent_skill_upgrade_recovery_conflict"@,
        "agent_skill_upgrade_preparation_exhausted"@,
    ].contains(code@);
    let ordinary = if retryable {
        class is Unavailable
    } else if code@ == "attachment_upload_conflict"@ || code@ == "agent_skill_upgrade_conflict"@ {
        class is IdentityConflict
    } else if skill {
        hosted_failure_skill_code(class) == Some(code@)
    } else if code@ == "at_capacity"@ {
        class is Capacity
    } else {
        class is Rejected
    };
    (class is LedgerHold && hosted_ledger_hold_rule(code, detail, true))
        || (ordinary && hosted_ledger_hold_rule(code, detail, false))
}

pub open spec fn hosted_command_receipt_status_rule(
    position: usize, index: u32, exit: i32, valid: bool,
) -> bool {
    let wire_max = 4294967295int;
    let capped = if position as int <= wire_max { position as int } else { wire_max };
    valid == (index as int == capped && exit == 0)
}

pub open spec fn hosted_completed_command_rule(position: int, receipt: CommandReceipt) -> bool {
    let wire_max = 4294967295int;
    let capped = if position <= wire_max { position } else { wire_max };
    receipt.index as int == capped && receipt.exit_code == 0
        && cma_runtime_wire::runtime_ledger_maintenance::ledger_hex_sha256_rule(
            vstd::utf8::encode_utf8(receipt.stdout_sha256@))
        && cma_runtime_wire::runtime_ledger_maintenance::ledger_hex_sha256_rule(
            vstd::utf8::encode_utf8(receipt.stderr_sha256@))
}

pub open spec fn hosted_command_receipts_rule(receipts: Seq<CommandReceipt>, expected: usize, valid: bool) -> bool {
    valid == (receipts.len() == expected
        && forall|i: int| 0 <= i < receipts.len() ==> hosted_completed_command_rule(i, #[trigger] receipts[i]))
}

pub open spec fn hosted_git_revision_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn hosted_git_revision_id_rule(bytes: Seq<u8>, valid: bool) -> bool {
    valid == ((bytes.len() == 40 || bytes.len() == 64)
        && forall|i: int| 0 <= i < bytes.len() ==> hosted_git_revision_byte(#[trigger] bytes[i]))
}

pub open spec fn hosted_operation_name_rule(operation: WireOperation, result: &str) -> bool {
    result@ == match operation {
        WireOperation::Browser => "observe agent browser"@,
        WireOperation::BrowserControl => "control agent browser"@,
        WireOperation::UploadAgentAttachment => "upload agent attachment"@,
        WireOperation::ListAgentFiles => "list agent files"@,
        WireOperation::ReadAgentFile => "read agent file"@,
        WireOperation::WriteAgentFile => "write agent file"@,
        WireOperation::DeleteAgentFile => "delete agent file"@,
        WireOperation::RenameAgentFile => "rename agent file"@,
        WireOperation::CacheSkillArchive => "cache skill archive"@,
        WireOperation::RuntimeStatus => "runtime status"@,
        WireOperation::PreparedAgentStatus => "prepared agent status"@,
        WireOperation::ToolProxyStatus => "runtime tool endpoint status"@,
        WireOperation::Resources => "resources"@,
    }
}

}
