use cma_sandbox_domain::{
    agent_work::ResolvedAgentSkill, profiles::SkillSource, SandboxModelError,
};
use cma_types::SkillId;

#[test]
fn retained_archive_preserves_text_and_digest_boundaries() {
    let archive = ResolvedAgentSkill {
        source: SkillSource::Ornn,
        id: SkillId("legacy catalogue/identifier".into()),
        name: Some("label with interior space".into()),
        version: "@legacy-version".into(),
        archive_sha256: "a".repeat(64),
    };
    let invalid = Err(SandboxModelError::invalid_value(
        "agent.work.resolved_skills",
    ));
    assert_eq!(archive.validate(), Ok(()));

    let mut changed = archive.clone();
    changed.name = None;
    changed.version = "é".repeat(128);
    assert_eq!(changed.validate(), Ok(()));
    changed.version.push('a');
    assert_eq!(changed.validate(), invalid);

    for name in ["", "\u{2000}label", "label\u{00a0}", "label\u{0085}text"] {
        let mut changed = archive.clone();
        changed.name = Some(name.into());
        assert_eq!(changed.validate(), invalid, "{name:?}");
    }

    for digest in ["a".repeat(63), "A".repeat(64), "g".repeat(64)] {
        let mut changed = archive.clone();
        changed.archive_sha256 = digest.clone();
        assert_eq!(changed.validate(), invalid, "{digest}");
    }

    let mut changed = archive;
    changed.id = SkillId("é".repeat(128));
    assert_eq!(changed.validate(), Ok(()));
    changed.id.0.push('a');
    assert_eq!(changed.validate(), invalid);
    changed.id.0.clear();
    assert_eq!(changed.validate(), invalid);
}

#[test]
fn resolution_preserves_warm_history_and_archive_refusal_order() {
    use cma_sandbox_domain::agent_skill_records::{AgentSkillInstallation, MAX_ATTEMPTS};
    use cma_sandbox_domain::agent_work::AgentWorkState;
    use cma_sandbox_domain::profiles::SkillRef;

    let reference = |id: &str| SkillRef {
        source: SkillSource::Ornn,
        id: SkillId(id.into()),
        version: Some("requested".into()),
    };
    let archive = |id: &str| ResolvedAgentSkill {
        source: SkillSource::Ornn,
        id: SkillId(id.into()),
        name: None,
        version: "resolved".into(),
        archive_sha256: "c".repeat(64),
    };
    let profile = [reference("one"), reference("two")];
    let mut work = AgentWorkState::settled("ready".into());
    work.warm_conversation_id = Some(" padded".into());
    work.live_skills = vec![AgentSkillInstallation::new(reference("three")); MAX_ATTEMPTS + 1];
    work.resolved_skills = Some(vec![archive("two"), archive("one")]);
    let invalid = |field| Err(SandboxModelError::invalid_value(field));
    assert_eq!(
        work.validate_resolved_skills(&profile),
        invalid("agent.work.warm_conversation_id")
    );
    work.warm_conversation_id = Some("é".repeat(256));
    assert_eq!(
        work.validate_resolved_skills(&profile),
        invalid("agent.work.live_skills")
    );
    work.live_skills.clear();
    assert_eq!(
        work.validate_resolved_skills(&profile),
        invalid("agent.work.resolved_skills")
    );
    work.resolved_skills.as_mut().unwrap().swap(0, 1);
    assert_eq!(work.validate_resolved_skills(&profile), Ok(()));
    work.resolved_skills = None;
    assert_eq!(work.validate_resolved_skills(&profile), Ok(()));
    work.warm_conversation_id.as_mut().unwrap().push('a');
    assert_eq!(
        work.validate_resolved_skills(&profile),
        invalid("agent.work.warm_conversation_id")
    );
}
