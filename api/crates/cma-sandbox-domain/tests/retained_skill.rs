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
