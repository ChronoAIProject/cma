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

#[test]
fn agent_snapshot_compares_its_original_reference_and_content() {
    use cma_sandbox_domain::profiles::agent::{same_agent_profile_snapshot, AgentProfileSnapshot};
    use cma_types::AgentProfileId;

    let original = AgentProfileSnapshot {
        id: AgentProfileId("profile".to_owned()),
        revision: 9,
        digest: "digest".to_owned(),
        content: AgentProfileContent {
            isolated_agent: false,
            model: None,
            thinking_effort: ThinkingEffort::High,
            permission_level: PermissionLevel::Guarded,
            skills: Vec::new(),
            system_prompt: String::new(),
        },
    };
    assert!(same_agent_profile_snapshot(&original, &original.clone()));
    let mut changed = original.clone();
    changed.revision = 10;
    assert_ne!(original, changed);
    changed = original.clone();
    changed.digest = "other digest".to_owned();
    assert_ne!(original, changed);
    changed = original.clone();
    changed.id = AgentProfileId("other".to_owned());
    assert_ne!(original, changed);
    changed = original.clone();
    changed.content.system_prompt = "other prompt".to_owned();
    assert_ne!(original, changed);
}
