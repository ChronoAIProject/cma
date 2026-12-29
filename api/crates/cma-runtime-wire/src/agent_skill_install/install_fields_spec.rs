use vstd::string::StringSliceAdditionalSpecFns;
use super::skill_request_operation_rule;

verus! {
pub open spec fn skill_operation_text_rule(agent: &str, skill: &str, sequence: Option<u64>, text: Seq<char>) -> bool {
    skill_operation_text_rule_from_views(agent@, skill@, sequence, text)
}

pub open spec fn skill_operation_text_rule_from_views(agent: Seq<char>, skill: Seq<char>, sequence: Option<u64>, text: Seq<char>) -> bool {
    let prefix = "agent:"@ + agent + ":skill:"@ + skill;
    match sequence {
        None => text =~= prefix + ":install:v1"@,
        Some(sequence) => text =~= prefix + ":upgrade:"@
            + crate::agent_process_identity::unsigned_decimal_representation(sequence) + ":v1"@,
    }
}

pub open spec fn assemble_install_rule(agent: AgentSlot, skill: AgentSkill, upgrade: Option<Box<AgentSkillUpgrade>>, output: &AgentSkillInstallRequest) -> bool {
    &&& output.agent_id == agent
    &&& output.skill == skill
    &&& output.upgrade == upgrade
    &&& output.request_sha256@.len() == 0
    &&& skill_request_operation_rule(output, output.operation_id@)
}

pub open spec fn assemble_upgrade_rule(
    agent: AgentSlot,
    skill: AgentSkill,
    previous: AgentSkill,
    previous_receipt: Option<AgentSkillInstallReceipt>,
    sequence: u64,
    output: &AgentSkillInstallRequest,
) -> bool {
    &&& output.agent_id == agent
    &&& output.skill == skill
    &&& output.request_sha256@.len() == 0
    &&& skill_request_operation_rule(output, output.operation_id@)
    &&& match output.upgrade {
        Some(upgrade) => upgrade.sequence == sequence
            && upgrade.previous == previous
            && upgrade.previous_receipt == previous_receipt,
        None => false,
    }
}

pub open spec fn skill_material_rule(request: &AgentSkillInstallRequest, values: CurrentSkillMaterial<'_>) -> bool {
    values == (&request.agent_id, &request.skill.id, &request.skill.name, &request.skill.version, &request.skill.archive_sha256)
}

pub open spec fn upgrade_material_rule(upgrade: &AgentSkillUpgrade, values: PreviousSkillMaterial<'_>) -> bool {
    values == (upgrade.sequence, &upgrade.previous.id, &upgrade.previous.name, &upgrade.previous.version,
        &upgrade.previous.archive_sha256, &upgrade.previous_receipt)
}

pub open spec fn install_material_encoding(before: Seq<u8>, after: Seq<u8>, content: Seq<u8>, previous: Option<&[u8]>) -> bool {
    let base = before + b"chrono.agent.skill.install.v1\0"@ + content;
    after =~= match previous {
        Some(previous) => base + b"\0upgrade:v1\0"@ + previous@,
        None => base,
    }
}

}
