use cma_operation_runner::fenced_timeout::start_agent_skills::*;

#[test]
fn startup_skills_retain_all_positions_and_fields_before_accepting_the_locator() {
    let expected = StartupSkillMaterial {
        id: "skill",
        version: "v1",
        digest: "archive",
    };
    let actual = StartupRuntimeSkill {
        id: "skill",
        version: Some("v1"),
        digest: "archive",
        locator: "https://example.invalid/skill",
    };
    assert_eq!(startup_skill_step(1, 0, 0, None), StartupSkillStep::Refuse);
    assert_eq!(startup_skill_step(1, 1, 2, None), StartupSkillStep::Refuse);
    assert_eq!(startup_skill_step(1, 1, 1, None), StartupSkillStep::Done);
    assert_eq!(startup_skill_step(1, 1, 0, None), StartupSkillStep::Read(0));
    assert_eq!(
        startup_skill_step(1, 1, 0, Some((expected, actual))),
        StartupSkillStep::Locator(actual.locator)
    );
    for changed in [
        StartupRuntimeSkill {
            id: "other",
            ..actual
        },
        StartupRuntimeSkill {
            version: None,
            ..actual
        },
        StartupRuntimeSkill {
            version: Some("v2"),
            ..actual
        },
        StartupRuntimeSkill {
            digest: "other",
            ..actual
        },
    ] {
        assert_eq!(
            startup_skill_step(1, 1, 0, Some((expected, changed))),
            StartupSkillStep::Refuse
        );
    }
}

#[test]
fn startup_skill_locator_bounds_the_original_url_and_rejects_credentials_and_fragments() {
    let good = StartupParsedLocator {
        scheme: "https",
        host: Some("example.invalid"),
        username: "",
        password: None,
        fragment: None,
    };
    assert_eq!(startup_locator_step(2048, None), StartupLocatorStep::Parse);
    assert_eq!(startup_locator_step(2049, None), StartupLocatorStep::Refuse);
    assert_eq!(
        startup_locator_step(2048, Some(None)),
        StartupLocatorStep::Refuse
    );
    assert_eq!(
        startup_locator_step(2048, Some(Some(good))),
        StartupLocatorStep::Accept
    );
    for changed in [
        StartupParsedLocator {
            scheme: "http",
            ..good
        },
        StartupParsedLocator { host: None, ..good },
        StartupParsedLocator {
            username: "user",
            ..good
        },
        StartupParsedLocator {
            password: Some("password"),
            ..good
        },
        StartupParsedLocator {
            fragment: Some(""),
            ..good
        },
    ] {
        assert_eq!(
            startup_locator_step(2048, Some(Some(changed))),
            StartupLocatorStep::Refuse
        );
    }
}
