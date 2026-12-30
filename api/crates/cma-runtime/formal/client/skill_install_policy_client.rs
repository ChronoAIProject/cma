use cma_runtime::skill_install_policy::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_skill_version(value: &[u8]) {
    let selected = skill_version_allowed(Some(value));
    let absent = skill_version_allowed(None);
    let empty = skill_version_allowed(Some(b""));
    let one = skill_version_allowed(Some(b"a"));
    assert(selected == (1 <= value@.len() <= 256) && absent && !empty && one); // checks skill_version_rule with skill_install_policy_client::check_skill_version in journal_operation::skill_policy_uses_actual_upgrade_fields
}

pub fn check_skill_install(evidence: SkillInstallEvidence<'_>) {
    let result = skill_install_refusal(evidence);
    let agent = "";
    proof {
        reveal_strlit("");
        assert(agent.spec_bytes() =~= Seq::<u8>::empty());
    }
    let invalid = skill_install_refusal(SkillInstallEvidence {
        agent,
        ..evidence
    });
    assert(invalid == Some(SkillInstallRefusal::AgentName)); // checks skill_install_refusal_rule with skill_install_policy_client::check_skill_install in journal_operation::skill_policy_uses_actual_upgrade_fields
    assert((result is None) ==> evidence.current.id@ != "nyxid"@);
    assert((result is None && evidence.upgrade is Some) ==> evidence.upgrade->Some_0.sequence > 0);
}

}
