//! Reconstruct receipts from immutable material, never from a fresh catalog lookup.
use layer2_core::sandbox::{Agent, AgentSkillInstallStatus, ResolvedAgentSkill};
use layer3_adapter::{AgentSkill, AgentSkillInstallReceipt, AgentSkillInstallRequest, AgentSlot};
use std::collections::BTreeMap;

use crate::rules::{skill_step, SkillStep};

// formal: core — Legacy Agent live-skill receipt graph, BTreeMap, and adapter constructors apply the proved per-entry history selection | rules::skill_step
pub fn request(
    agent: &Agent,
    current: AgentSkill,
    previous: Option<AgentSkill>,
) -> AgentSkillInstallRequest {
    let slot = AgentSlot::new(agent.id.as_str());
    let mut receipts = BTreeMap::new();
    for (index, installation) in agent.work.live_skills.iter().enumerate() {
        let plan = skill_step(
            index,
            agent.work.live_skills.len(),
            installation.material.is_some(),
            installation.previous.is_some(),
            installation.status == AgentSkillInstallStatus::Installed,
        );
        let Some(material) = &installation.material else {
            continue;
        };
        let (last, retain_receipt, request) = match plan {
            SkillStep::Skip => continue,
            SkillStep::New {
                current: last,
                retain_receipt,
            } => {
                let target = if last {
                    current.clone()
                } else {
                    identity(material)
                };
                (
                    last,
                    retain_receipt,
                    AgentSkillInstallRequest::new(slot.clone(), target),
                )
            }
            SkillStep::Upgrade {
                current: last,
                retain_receipt,
                sequence,
            } => {
                let target = if last {
                    current.clone()
                } else {
                    identity(material)
                };
                let old = installation
                    .previous
                    .as_ref()
                    .expect("upgrade has a retained previous locator");
                let previous = if last {
                    previous.clone().expect("validated previous locator")
                } else {
                    identity(old)
                };
                let request = AgentSkillInstallRequest::upgrade(
                    slot.clone(),
                    target,
                    previous,
                    receipts.get(&material.id).cloned(),
                    sequence,
                );
                (last, retain_receipt, request)
            }
        };
        if last {
            return request;
        }
        if retain_receipt {
            receipts.insert(
                material.id.clone(),
                AgentSkillInstallReceipt::from_request(&request),
            );
        }
    }
    unreachable!("current material is durably pinned before constructing a request")
}
// formal: blocked — Legacy skill identifier and allocated String fields are projected into the adapter locator | skill_cases::request_skill
fn identity(material: &ResolvedAgentSkill) -> AgentSkill {
    AgentSkill {
        id: material.id.as_str().into(),
        name: material.name.clone(),
        version: Some(material.version.clone()),
        archive_sha256: material.archive_sha256.clone(),
        source_url: String::new(),
    }
}
