use cma_runtime_wire::agent_skill_install::{
    select_skill_install_sequence, skill_install_refusal_code_rule,
    skill_install_sequence_selection_rule, AgentSkillUpgradeRefusal as SkillInstallRefusal,
};

verus! {

pub fn check_skill_install_refusal_code(refusal: SkillInstallRefusal) {
    use SkillInstallRefusal::*;
    let actual = refusal.code();
    let ghost expected = match refusal {
        Modified => "agent_skill_upgrade_modified",
        PreviousUnavailable => "agent_skill_upgrade_previous_unavailable",
        RetentionFull => "agent_skill_upgrade_retention_full",
        RecoveryConflict => "agent_skill_upgrade_recovery_conflict",
        PreparationExhausted => "agent_skill_upgrade_preparation_exhausted",
    };
    assert(actual@ == expected@); // checks skill_install_refusal_code_rule with check_skill_install_refusal_code in skill_install_selection::skill_upgrade_refusals_keep_exact_const_codes_and_errors

    let modified = Modified.code();
    let previous = PreviousUnavailable.code();
    let retention = RetentionFull.code();
    let conflict = RecoveryConflict.code();
    let exhausted = PreparationExhausted.code();
    assert(modified@ == "agent_skill_upgrade_modified"@);
    assert(previous@ == "agent_skill_upgrade_previous_unavailable"@);
    assert(retention@ == "agent_skill_upgrade_retention_full"@);
    assert(conflict@ == "agent_skill_upgrade_recovery_conflict"@);
    assert(exhausted@ == "agent_skill_upgrade_preparation_exhausted"@);
}

proof fn skill_install_refusal_code_literals() {
    use SkillInstallRefusal::*;
    assert(skill_install_refusal_code_rule(Modified, "agent_skill_upgrade_modified"));
    assert(skill_install_refusal_code_rule(PreviousUnavailable, "agent_skill_upgrade_previous_unavailable"));
    assert(skill_install_refusal_code_rule(RetentionFull, "agent_skill_upgrade_retention_full"));
    assert(skill_install_refusal_code_rule(RecoveryConflict, "agent_skill_upgrade_recovery_conflict"));
    assert(skill_install_refusal_code_rule(PreparationExhausted, "agent_skill_upgrade_preparation_exhausted"));
    reveal_strlit("agent_skill_upgrade_preparation_exhausted");
    reveal_strlit("agent_skill_upgrade_preparation_exhausted ");
    assert(!skill_install_refusal_code_rule(PreparationExhausted, "agent_skill_upgrade_preparation_exhausted "));
}

pub fn check_skill_install_sequence_selection(sequence: Option<u64>) {
    let result = select_skill_install_sequence(sequence);
    let ghost expected = if sequence is Some { sequence->Some_0 } else { 0 };
    assert(result == expected); // checks skill_install_sequence_selection_rule with check_skill_install_sequence_selection in skill_install_selection::skill_request_sequence_selects_only_the_present_upgrade

    let absent = select_skill_install_sequence(None);
    let explicit_zero = select_skill_install_sequence(Some(0));
    let first = select_skill_install_sequence(Some(1));
    let later = select_skill_install_sequence(Some(37));
    let penultimate = select_skill_install_sequence(Some(18_446_744_073_709_551_614u64));
    let last = select_skill_install_sequence(Some(18_446_744_073_709_551_615u64));
    assert(absent == 0);
    assert(explicit_zero == 0);
    assert(first == 1);
    assert(later == 37);
    assert(penultimate == 18_446_744_073_709_551_614u64);
    assert(last == 18_446_744_073_709_551_615u64);
}

proof fn skill_install_sequence_selection_literals() {
    assert(skill_install_sequence_selection_rule(None, 0));
    assert(skill_install_sequence_selection_rule(Some(0), 0));
    assert(skill_install_sequence_selection_rule(Some(1), 1));
    assert(skill_install_sequence_selection_rule(Some(7), 7));
    assert(skill_install_sequence_selection_rule(Some(37), 37));
    assert(skill_install_sequence_selection_rule(Some(18_446_744_073_709_551_614u64), 18_446_744_073_709_551_614u64));
    assert(skill_install_sequence_selection_rule(Some(18_446_744_073_709_551_615u64), 18_446_744_073_709_551_615u64));
}

}

verus! {
pub fn check_skill_request_sequence(request: &cma_runtime_wire::AgentSkillInstallRequest) {
    let sequence = request.sequence();
    let ghost expected = if request.upgrade is Some { request.upgrade->Some_0.sequence } else { 0 };
    assert(sequence == expected); // checks skill_request_sequence_rule with check_skill_request_sequence in skill_install_selection::skill_request_sequence_selects_only_the_present_upgrade
}
}
