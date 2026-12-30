use cma_sandbox_domain::profiles::{
    AgentProfileContent, PermissionLevel, SkillRef, SkillSource, ThinkingEffort,
};
use cma_types::SkillId;

#[test]
fn retained_skill_versions_preserve_optional_text() {
    let unpinned = SkillRef {
        source: SkillSource::Ornn,
        id: SkillId("skill".to_owned()),
        version: None,
    };
    assert_eq!(unpinned, unpinned.clone());
    assert_ne!(
        unpinned,
        SkillRef {
            version: Some(String::new()),
            ..unpinned.clone()
        }
    );
}

#[test]
fn retained_agent_profiles_preserve_settings_and_skill_order() {
    let profile = AgentProfileContent {
        isolated_agent: false,
        model: None,
        thinking_effort: ThinkingEffort::High,
        permission_level: PermissionLevel::Guarded,
        skills: vec![
            SkillRef {
                source: SkillSource::Ornn,
                id: SkillId("skill-first".to_owned()),
                version: Some("v1".to_owned()),
            },
            SkillRef {
                source: SkillSource::Ornn,
                id: SkillId("skill-second".to_owned()),
                version: None,
            },
        ],
        system_prompt: "recorded".to_owned(),
    };

    assert_eq!(profile, profile.clone());
    let mut changed = profile.clone();
    changed.skills.swap(0, 1);
    assert_ne!(profile, changed);
    let mut changed = profile.clone();
    changed.skills[0].version = Some("v2".to_owned());
    assert_ne!(profile, changed);
    let mut changed = profile.clone();
    changed.system_prompt = "changed".to_owned();
    assert_ne!(profile, changed);
    let mut changed = profile.clone();
    changed.model = Some(String::new());
    assert_ne!(profile, changed);
}
