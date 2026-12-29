pub use self::sequence_selection::select_skill_install_sequence;

verus! {

pub open spec fn skill_install_refusal_code_rule(refusal: AgentSkillUpgradeRefusal, code: &str) -> bool {
    let expected = match refusal {
        AgentSkillUpgradeRefusal::Modified => "agent_skill_upgrade_modified",
        AgentSkillUpgradeRefusal::PreviousUnavailable => "agent_skill_upgrade_previous_unavailable",
        AgentSkillUpgradeRefusal::RetentionFull => "agent_skill_upgrade_retention_full",
        AgentSkillUpgradeRefusal::RecoveryConflict => "agent_skill_upgrade_recovery_conflict",
        AgentSkillUpgradeRefusal::PreparationExhausted => "agent_skill_upgrade_preparation_exhausted",
    };
    code@ == expected@
}

pub open spec fn skill_install_sequence_selection_rule(sequence: Option<u64>) -> u64 {
    match sequence {
        Some(value) => value,
        None => 0,
    }
}

}
