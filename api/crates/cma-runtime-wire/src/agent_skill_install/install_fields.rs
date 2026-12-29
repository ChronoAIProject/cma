use super::{
    AgentSkill, AgentSkillInstallReceipt, AgentSkillInstallRequest, AgentSkillUpgrade, AgentSlot,
};
use crate::agent_process_identity::unsigned_decimal_text;
use crate::byte_sink::ByteSink;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("install_fields_spec.rs");

// Rule — Build the retained operation ID from the slot, skill and optional upgrade sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_operation_text_rule(agent, skill, sequence, result@)))]
pub fn skill_operation_id(agent: &str, skill: &str, sequence: Option<u64>) -> String {
    let mut result = "agent:".to_owned();
    result.push_str(agent);
    result.push_str(":skill:");
    result.push_str(skill);
    match sequence {
        Some(sequence) => {
            result.push_str(":upgrade:");
            result.push_str(&unsigned_decimal_text(sequence));
            result.push_str(":v1");
        }
        None => result.push_str(":install:v1"),
    }
    result
}

// Rule — Preserve all request material and construct its exact operation ID before hashing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures assemble_install_rule(agent, skill, upgrade, &result)))]
pub fn assemble_install(
    agent: AgentSlot,
    skill: AgentSkill,
    upgrade: Option<Box<AgentSkillUpgrade>>,
) -> AgentSkillInstallRequest {
    let mut value = AgentSkillInstallRequest {
        operation_id: String::new(),
        request_sha256: String::new(),
        agent_id: agent,
        skill,
        upgrade,
    };
    value.operation_id = value.expected_operation_id();
    value
}

// Rule — Retain both skill versions, the previous receipt and the exact sequence before hashing the upgrade request.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures assemble_upgrade_rule(agent, skill, previous, previous_receipt, sequence, &result),
))]
pub fn assemble_upgrade(
    agent: AgentSlot,
    skill: AgentSkill,
    previous: AgentSkill,
    previous_receipt: Option<AgentSkillInstallReceipt>,
    sequence: u64,
) -> AgentSkillInstallRequest {
    let upgrade = Box::new(AgentSkillUpgrade {
        sequence,
        previous,
        previous_receipt,
    });
    assemble_install(agent, skill, Some(upgrade))
}

pub type CurrentSkillMaterial<'a> = (
    &'a AgentSlot,
    &'a String,
    &'a Option<String>,
    &'a Option<String>,
    &'a String,
);
pub type PreviousSkillMaterial<'a> = (
    u64,
    &'a String,
    &'a Option<String>,
    &'a Option<String>,
    &'a String,
    &'a Option<AgentSkillInstallReceipt>,
);

// Rule — Select the exact current material tuple for JSON encoding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_material_rule(request, result)))]
pub fn skill_material(request: &AgentSkillInstallRequest) -> CurrentSkillMaterial<'_> {
    (
        &request.agent_id,
        &request.skill.id,
        &request.skill.name,
        &request.skill.version,
        &request.skill.archive_sha256,
    )
}

// Rule — Select the exact previous installation and receipt tuple for JSON encoding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures upgrade_material_rule(upgrade, result)))]
pub fn upgrade_material(upgrade: &AgentSkillUpgrade) -> PreviousSkillMaterial<'_> {
    (
        upgrade.sequence,
        &upgrade.previous.id,
        &upgrade.previous.name,
        &upgrade.previous.version,
        &upgrade.previous.archive_sha256,
        &upgrade.previous_receipt,
    )
}

// Rule — Append the install domain and serialized payload, then the upgrade domain and payload if present.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures install_material_encoding(old(sink).written(), final(sink).written(), content@, previous),
))]
pub fn encode_install_material(sink: &mut impl ByteSink, content: &[u8], previous: Option<&[u8]>) {
    sink.append(b"chrono.agent.skill.install.v1\0");
    sink.append(content);
    if let Some(previous) = previous {
        sink.append(b"\0upgrade:v1\0");
        sink.append(previous);
    }
}
