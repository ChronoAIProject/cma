use cma_sandbox_ops::agent_skills::*;
use cma_sandbox_ops::agent_worker::support::validate_runtime_skills;
use cma_sandbox_ops::skill_rules::*;
use layer2_core::profiles::{SkillRef, SkillSource};
use layer2_core::sandbox::ResolvedAgentSkill;
use layer2_core::SkillId;
use layer3_adapter::AgentSkill;

#[test]
fn skill_id_rule() {
    assert!(safe_skill_id(&"a".repeat(64)));
    for refused in ["", ".", "a.b", "a/b", "é", "a b"] {
        assert!(!safe_skill_id(refused), "{refused}");
    }
    assert!(!safe_skill_id(&"a".repeat(65)));
}

#[test]
fn skill_decimal_rule() {
    assert!(skill_decimal(b"0"));
    assert!(skill_decimal(b"19"));
    assert!(!skill_decimal(b"09"));
    assert!(!skill_decimal(b""));
    assert!(!skill_decimal(b"1a"));
}

#[test]
fn skill_release_rule() {
    assert!(canonical_ornn_version("1234567890.123456789"));
    for refused in [
        "01.0",
        "1.00",
        "1.2.3",
        "1.",
        ".1",
        "1",
        "12345678901.123456789",
    ] {
        assert!(!canonical_ornn_version(refused), "{refused}");
    }
}

#[test]
fn skill_tag_rule() {
    assert!(skill_tag(b"@stable-2"));
    assert!(skill_tag(format!("@{}", "a".repeat(50)).as_bytes()));
    assert!(!skill_tag(format!("@{}", "a".repeat(51)).as_bytes()));
    for refused in ["@", "@9", "@Stable", "@a.b", "a"] {
        assert!(!skill_tag(refused.as_bytes()));
    }
}

#[test]
fn skill_name_rule() {
    assert!(safe_skill_name(&"é".repeat(128)));
    assert!(!safe_skill_name(&"é".repeat(129)));
    assert!(!safe_skill_name("trim "));
    assert!(!safe_skill_name("a\u{0085}b"));
    assert!(!safe_skill_name(""));
}

fn reference(version: Option<&str>) -> SkillRef {
    SkillRef {
        id: SkillId("component".into()),
        source: SkillSource::Ornn,
        version: version.map(str::to_owned),
    }
}

#[test]
fn skill_request_rule() {
    assert_eq!(requested_version(&reference(None), 3), Ok(None));
    assert_eq!(requested_version(&reference(Some("")), 3), Ok(None));
    assert_eq!(
        requested_version(&reference(Some("0.2")), 3),
        Ok(Some("0.2"))
    );
    assert_eq!(
        requested_version(&reference(Some("@stable")), 3),
        Ok(Some("@stable"))
    );
    assert_eq!(requested_version(&reference(Some("@9")), 3), Err(AgentSkillResolutionError::Invalid(
        "skill reference 3: Ornn skill version is neither a literal release nor a supported dist-tag".into())));
    let mut bad = reference(Some("@9"));
    bad.id = SkillId("..".into());
    assert_eq!(
        requested_version(&bad, 3),
        Err(AgentSkillResolutionError::Invalid(
            "skill reference 3: Ornn skill id is not a safe runtime name".into()
        ))
    );
    assert_eq!(
        skill_request(false, b"..", Some(b"bad")),
        SkillRequest::UnsupportedSource
    );
}

fn material(id: &str) -> ResolvedAgentSkill {
    ResolvedAgentSkill {
        source: SkillSource::Ornn,
        id: SkillId(id.into()),
        name: Some("Component".into()),
        version: "1.2".into(),
        archive_sha256: "a".repeat(64),
    }
}

struct DefaultWarmSkillResolver;

#[async_trait::async_trait]
impl AgentSkillResolver for DefaultWarmSkillResolver {
    async fn resolve(
        &self,
        _sandbox: &layer2_core::sandbox::Sandbox,
        _references: &[SkillRef],
    ) -> Result<Vec<ResolvedAgentSkill>, AgentSkillResolutionError> {
        unreachable!("warm defaults should not delegate to the Sandbox resolver")
    }

    fn runtime_skills(
        &self,
        _material: &[ResolvedAgentSkill],
    ) -> Result<Vec<AgentSkill>, AgentSkillResolutionError> {
        unreachable!("warm defaults should not delegate to the Sandbox resolver")
    }
}

#[tokio::test]
async fn default_warm_skill_call_rule() {
    let resolver: &dyn AgentSkillResolver = &DefaultWarmSkillResolver;
    let owner = layer2_core::SubjectId("owner".into());
    assert!(matches!(resolver.resolve_warm(&owner, &[]).await, Ok(items) if items.is_empty()));
    assert!(matches!(resolver.warm_archives(&owner, &[]).await, Ok(items) if items.is_empty()));

    let refusal =
        AgentSkillResolutionError::Unavailable("public warm skill source is not composed".into());
    assert_eq!(
        resolver
            .resolve_warm(&owner, &[reference(Some("1.2"))])
            .await
            .err(),
        Some(refusal.clone())
    );
    assert_eq!(
        resolver
            .warm_archives(&owner, &[material("component")])
            .await
            .err(),
        Some(refusal)
    );
}

#[test]
fn skill_limit_rule() {
    let mut items: Vec<_> = (0..32)
        .map(|index| material(&format!("item-{index}")))
        .collect();
    assert!(validate_material(&items).is_ok());
    items.push(material("extra"));
    assert_eq!(
        validate_material(&items),
        Err(AgentSkillResolutionError::Invalid(
            "skill reference 0: skill selection exceeds the reference limit".into()
        ))
    );
}

#[test]
fn skill_material_rule() {
    let valid = material("component");
    assert!(validate_material(std::slice::from_ref(&valid)).is_ok());
    assert_eq!(
        validate_material(&[valid.clone(), valid]),
        Err(AgentSkillResolutionError::Invalid(
            "skill reference 1: persisted skill selection is invalid".into()
        ))
    );
    let mut invalid = material("component");
    invalid.archive_sha256 = "A".repeat(64);
    assert!(validate_material(&[invalid]).is_err());
}

#[test]
fn skill_count_rule() {
    assert!(validate_skill_selection(&[], &[]).is_ok());
    assert_eq!(
        validate_skill_selection(&[reference(None)], &[]),
        Err(AgentSkillResolutionError::Invalid(
            "skill reference 0: skill selection changed the reference count".into()
        ))
    );
}

#[test]
fn skill_pin_rule() {
    let actual = material("component");
    assert!(
        validate_skill_selection(&[reference(Some("1.2"))], std::slice::from_ref(&actual)).is_ok()
    );
    assert!(
        validate_skill_selection(&[reference(Some("@stable"))], std::slice::from_ref(&actual))
            .is_ok()
    );
    assert_eq!(
        validate_skill_selection(&[reference(Some("1.3"))], &[actual]),
        Err(AgentSkillResolutionError::Invalid(
            "skill reference 0: skill selection changed the reference identity or literal pin"
                .into()
        ))
    );
}

#[test]
fn runtime_skill_rule() {
    let expected = material("component");
    let mut received = AgentSkill {
        id: "component".into(),
        name: None,
        version: Some("1.2".into()),
        archive_sha256: "a".repeat(64),
        source_url: "https://example.invalid/material".into(),
    };
    assert!(validate_runtime_skills(
        std::slice::from_ref(&expected),
        std::slice::from_ref(&received)
    )
    .is_ok());
    received.archive_sha256 = "b".repeat(64);
    let error = validate_runtime_skills(&[expected], &[received]).unwrap_err();
    assert_eq!(error.class(), "agent_skill_invalid");
    assert!(!error.is_retryable());
}

#[test]
fn skill_url_rule() {
    assert!(skill_url(2048, true, true, true, true));
    assert!(!skill_url(2049, true, true, true, true));
    assert!(!skill_url(2048, true, true, true, false));
    let origin = reqwest::Url::parse("https://example.invalid/#fragment").unwrap();
    assert!(skill_download_url(&origin, "component", "1.2").is_err());
}

#[test]
fn skill_origin_rule() {
    let accepted = parse_platform_origin("https://example.invalid").unwrap();
    assert_eq!(accepted.as_str(), "https://example.invalid/");
    for refused in [
        "https://example.invalid/",
        "https://example.invalid/?q=1",
        "http://example.invalid",
        "https://u@example.invalid",
        "https://EXAMPLE.invalid",
    ] {
        assert_eq!(
            parse_platform_origin(refused),
            Err("agent skill platform origin must be one canonical HTTPS origin".into())
        );
    }
}

#[test]
fn lineage_rule() {
    let mut facts = LineageFacts {
        agent: "agent",
        agent_sandbox: "sandbox",
        agent_workspace: "workspace",
        agent_worktree: "worktree",
        owner: "owner",
        sandbox: "sandbox",
        sandbox_owner: "owner",
        workspace: "workspace",
        workspace_sandbox: "sandbox",
        workspace_owner: "owner",
        worktree: "worktree",
        worktree_workspace: "workspace",
        worktree_sandbox: "sandbox",
        worktree_owner: "owner",
        worktree_agent: Some("agent"),
        actual_path: "/home/.worktrees/wt-1",
        expected_path: "/home/.worktrees/wt-1",
        branch_matches: true,
        resolved_commit: None,
        base_commit: "",
        no_runtime_effects: true,
        same_lifecycle: true,
    };
    facts.worktree_owner = "foreign";
    assert!(!lineage_valid(facts));
    facts.worktree_owner = "owner";
    assert!(lineage_valid(facts));
    facts.no_runtime_effects = false;
    assert!(!lineage_valid(facts));
    facts.base_commit = "commit";
    facts.resolved_commit = Some("commit");
    assert!(lineage_valid(facts));
    facts.worktree_agent = None;
    assert!(!lineage_valid(facts));
}

#[test]
fn resolved_reference_roster_checks_every_entry_before_credentials() {
    let entry = |id: String, version: Option<&str>| SkillRef {
        id: SkillId(id),
        source: SkillSource::Ornn,
        version: version.map(str::to_owned),
    };
    let roster = (0..32)
        .map(|position| entry(format!("skill-{position}"), None))
        .collect::<Vec<_>>();
    assert_eq!(admit_ornn_references(&[]), Ok(false));
    assert_eq!(admit_ornn_references(&roster), Ok(true));
    let mut oversized = roster;
    oversized.push(entry("..".into(), Some("@9")));
    assert_eq!(
        admit_ornn_references(&oversized),
        Err(AgentSkillResolutionError::Invalid(
            "a profile may reference at most 32 skills".into(),
        )),
    );
    let mut duplicate = [
        entry("first".into(), Some("1.2")),
        entry("second".into(), Some("@stable")),
        entry("first".into(), Some("2.1")),
    ];
    assert_eq!(
        admit_ornn_references(&duplicate),
        Err(AgentSkillResolutionError::Invalid(
            "skill reference 2: skill id duplicates another home entry".into(),
        )),
    );
    duplicate[2].version = Some("@9".into());
    assert_eq!(
        admit_ornn_references(&duplicate),
        Err(AgentSkillResolutionError::Invalid(
            "skill reference 2: Ornn skill version is neither a literal release nor a supported dist-tag".into(),
        )),
    );
}

#[test]
fn persisted_material_validates_the_whole_roster() {
    let mut rows = vec![material("first"), material("second"), material("third")];
    assert_eq!(validate_material(&[]), Ok(()));
    assert_eq!(validate_material(&rows), Ok(()));
    rows[2].id = rows[0].id.clone();
    assert_eq!(
        validate_material(&rows),
        Err(AgentSkillResolutionError::Invalid(
            "skill reference 2: persisted skill selection is invalid".into(),
        ))
    );
    rows[2] = material("third");
    for invalid in [
        ResolvedAgentSkill {
            version: "1.2.3".into(),
            ..rows[2].clone()
        },
        ResolvedAgentSkill {
            name: Some(" invalid".into()),
            ..rows[2].clone()
        },
        ResolvedAgentSkill {
            id: SkillId("..".into()),
            ..rows[2].clone()
        },
        ResolvedAgentSkill {
            archive_sha256: "A".repeat(64),
            ..rows[2].clone()
        },
    ] {
        rows[2] = invalid;
        assert_eq!(
            validate_material(&rows),
            Err(AgentSkillResolutionError::Invalid(
                "skill reference 2: persisted skill selection is invalid".into(),
            ))
        );
    }
    let mut limit = (0..32)
        .map(|i| material(&format!("x-{i}")))
        .collect::<Vec<_>>();
    assert_eq!(validate_material(&limit), Ok(()));
    limit.push(material("last"));
    assert_eq!(
        validate_material(&limit),
        Err(AgentSkillResolutionError::Invalid(
            "skill reference 0: skill selection exceeds the reference limit".into(),
        )),
    );
}

#[test]
fn selected_roster_preserves_first_reference_error() {
    let first = reference(Some("@stable"));
    let mut next = reference(Some("1.2"));
    next.id = SkillId("second".into());
    let original = [first.clone(), next.clone()];
    let valid = [material("component"), material("second")];
    assert_eq!(validate_skill_selection(&original, &valid), Ok(()));
    let mut different = valid.clone();
    different[1].version = "1.3".into();
    assert_eq!(
        validate_skill_selection(&original, &different),
        Err(AgentSkillResolutionError::Invalid(
            "skill reference 1: skill selection changed the reference identity or literal pin"
                .into(),
        )),
    );
    next.id = SkillId("foreign".into());
    next.version = Some("@9".into());
    assert_eq!(
        validate_skill_selection(&[first, next], &different),
        Err(AgentSkillResolutionError::Invalid(
            "skill reference 1: Ornn skill version is neither a literal release nor a supported dist-tag".into(),
        )),
    );
    assert_eq!(
        validate_skill_selection(&original, &valid[..1]),
        Err(AgentSkillResolutionError::Invalid(
            "skill reference 0: skill selection changed the reference count".into(),
        )),
    );
}
