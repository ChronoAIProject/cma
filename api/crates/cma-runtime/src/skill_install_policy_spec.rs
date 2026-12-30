use crate::journal_operation::journal_name_component;
use crate::enforcement::{lowercase_hex, same_bytes};
use cma_runtime_wire::agent_skill_install::skill_operation_text_rule_from_views;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn skill_version_rule(version: Option<&[u8]>, allowed: bool) -> bool {
    allowed == match version { None => true, Some(value) => 1 <= value@.len() <= 256 }
}

pub open spec fn distinct_skill_versions(left: Option<&[u8]>, right: Option<&[u8]>) -> bool {
    match (left, right) {
        (None, None) => false,
        (Some(left), Some(right)) => !same_bytes(left@, right@),
        _ => true,
    }
}

pub open spec fn current_skill_is_valid(evidence: SkillInstallEvidence<'_>) -> bool {
    let sequence = match evidence.upgrade {
        None => None,
        Some(upgrade) => Some(upgrade.sequence),
    };
    &&& evidence.current.id@ != "nyxid"@
    &&& evidence.current.id@ != "ornn-agent-manual-cli"@
    &&& skill_operation_text_rule_from_views(evidence.agent@, evidence.current.id@, sequence, evidence.operation@)
    &&& same_bytes(evidence.digest@, evidence.computed_digest@)
    &&& skill_version_rule(evidence.current.version, true)
    &&& lowercase_hex(evidence.current.archive@, 64)
}

pub open spec fn previous_skill_is_valid(evidence: SkillInstallEvidence<'_>) -> bool {
    match evidence.upgrade {
        None => true,
        Some(upgrade) => {
            &&& upgrade.sequence > 0
            &&& upgrade.previous.id@ == evidence.current.id@
            &&& distinct_skill_versions(upgrade.previous.version, evidence.current.version)
            &&& skill_version_rule(upgrade.previous.version, true)
            &&& lowercase_hex(upgrade.previous.archive@, 64)
            &&& match upgrade.previous_receipt {
                None => true,
                Some(receipt) => {
                    &&& same_bytes(receipt.agent@, evidence.agent.spec_bytes())
                    &&& same_bytes(receipt.skill@, evidence.current.id.spec_bytes())
                    &&& same_bytes(receipt.archive@, upgrade.previous.archive@)
                    &&& receipt.digest@.len() == 64
                },
            }
        },
    }
}

pub open spec fn skill_install_refusal_rule(
    evidence: SkillInstallEvidence<'_>, result: Option<SkillInstallRefusal>,
) -> bool {
    let agent = journal_name_component(evidence.agent.spec_bytes());
    let skill = journal_name_component(evidence.current.id.spec_bytes());
    if !agent {
        result == Some(SkillInstallRefusal::AgentName)
    } else if !skill {
        result == Some(SkillInstallRefusal::SkillName)
    } else if !current_skill_is_valid(evidence) {
        result == Some(SkillInstallRefusal::ImmutableRequest)
    } else if !previous_skill_is_valid(evidence) {
        result == Some(SkillInstallRefusal::PreviousInstallation)
    } else {
        result is None
    }
}

}
