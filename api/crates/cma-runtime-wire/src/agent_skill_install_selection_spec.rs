pub use install_fields::*;

pub use self::sequence_selection::select_skill_install_sequence;

verus! {

pub open spec fn skill_install_refusal_code_rule(refusal: AgentSkillUpgradeRefusal, code: &str) -> bool {
    ||| refusal is Modified && code@ == "agent_skill_upgrade_modified"@
    ||| refusal is PreviousUnavailable && code@ == "agent_skill_upgrade_previous_unavailable"@
    ||| refusal is RetentionFull && code@ == "agent_skill_upgrade_retention_full"@
    ||| refusal is RecoveryConflict && code@ == "agent_skill_upgrade_recovery_conflict"@
    ||| refusal is PreparationExhausted && code@ == "agent_skill_upgrade_preparation_exhausted"@
}

pub open spec fn skill_request_sequence_rule(request: &AgentSkillInstallRequest) -> u64 {
    match request.upgrade {
        Some(upgrade) => upgrade.sequence,
        None => 0,
    }
}

pub open spec fn skill_install_sequence_selection_rule(sequence: Option<u64>, result: u64) -> bool {
    (sequence.is_none() && result == 0) || sequence == Some(result)
}

pub open spec fn skill_request_operation_rule(request: &AgentSkillInstallRequest, operation: Seq<char>) -> bool {
    let upgrade = match request.upgrade { Some(upgrade) => Some(upgrade.sequence), None => None };
    skill_operation_text_rule_from_views(request.agent_id.0@, request.skill.id@, upgrade, operation)
}

pub open spec fn skill_receipt_match_rule(receipt: &AgentSkillInstallReceipt, request: &AgentSkillInstallRequest) -> bool {
    &&& receipt.agent_id.0@ == request.agent_id.0@
    &&& receipt.operation_id@ == request.operation_id@
    &&& receipt.request_sha256@ == request.request_sha256@
    &&& receipt.skill_id@ == request.skill.id@
    &&& receipt.archive_sha256@ == request.skill.archive_sha256@
}


pub open spec fn skill_receipt_copy_rule(receipt: &AgentSkillInstallReceipt, request: &AgentSkillInstallRequest) -> bool {
    skill_receipt_match_rule(receipt, request)
}

}
