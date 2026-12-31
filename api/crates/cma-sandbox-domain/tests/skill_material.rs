use cma_sandbox_domain::agent_skill_records::{
    effective, AgentSkillAdmissionOrigin, AgentSkillInstallStatus, AgentSkillInstallation,
};
use cma_sandbox_domain::agent_work::{AgentWorkState, ResolvedAgentSkill};
use cma_sandbox_domain::profiles::{SkillRef, SkillSource};
use cma_types::SkillId;
use serde_json::json;

#[test]
fn effective_material_keeps_latest_install_and_profile_fallback() {
    let id = SkillId("locale".into());
    let material = |id: &SkillId, version: &str| ResolvedAgentSkill {
        source: SkillSource::Ornn,
        id: id.clone(),
        name: None,
        version: version.into(),
        archive_sha256: "b".repeat(64),
    };
    let install = |id: &SkillId, version: &str, status, material| {
        let mut install = AgentSkillInstallation::new(SkillRef {
            source: SkillSource::Ornn,
            id: id.clone(),
            version: Some(version.into()),
        });
        install.status = status;
        install.material = material;
        install
    };

    let unrelated_id = SkillId("unrelated".into());
    let profile = material(&id, "profile-original");
    let first = material(&id, "first");
    let latest = material(&id, "latest");
    let mut work = AgentWorkState::settled("ready".into());
    work.resolved_skills = Some(vec![
        material(&unrelated_id, "other"),
        profile.clone(),
        material(&id, "profile-later"),
    ]);
    assert_eq!(effective(&work, &id), Some(&profile));

    use AgentSkillInstallStatus::{Failed, Installed, Pending};
    work.live_skills = vec![
        install(&id, "first", Installed, Some(first)),
        install(&id, "latest", Installed, Some(latest.clone())),
        install(&id, "pending", Pending, Some(material(&id, "pending"))),
        install(&id, "failed", Failed, Some(material(&id, "failed"))),
        install(
            &unrelated_id,
            "other",
            Installed,
            Some(material(&unrelated_id, "other")),
        ),
    ];
    assert_eq!(effective(&work, &id), Some(&latest));

    work.live_skills
        .push(install(&id, "no-material", Installed, None));
    assert_eq!(effective(&work, &id), Some(&profile));
    work.resolved_skills = Some(Vec::new());
    assert_eq!(effective(&work, &id), None);
    work.resolved_skills = None;
    assert_eq!(effective(&work, &id), None);
}

#[test]
fn installation_codec_preserves_names_defaults_and_unknown_fields() {
    let original = json!({
        "reference": { "source": "ornn", "id": "locale" },
        "status": "pending",
    });
    let mut installation: AgentSkillInstallation =
        serde_json::from_value(original.clone()).unwrap();
    assert_eq!(installation.preparation_retries, 0);
    assert_eq!(serde_json::to_value(&installation).unwrap(), original);
    installation.origin = Some(AgentSkillAdmissionOrigin {
        operation_id: "install-skill:1".into(),
        originating_fence: 8,
    });
    let mut with_origin = original.clone();
    with_origin["origin"] = json!({"operation_id": "install-skill:1", "originating_fence": 8});
    assert_eq!(serde_json::to_value(&installation).unwrap(), with_origin);
    assert_eq!(
        serde_json::from_value::<AgentSkillInstallation>(with_origin.clone()).unwrap(),
        installation
    );

    for mut invalid in [original.clone(), with_origin] {
        if invalid.get("origin").is_some() {
            invalid["origin"]["extra"] = json!(true);
        } else {
            invalid["reference"]["extra"] = json!(true);
        }
        assert!(serde_json::from_value::<AgentSkillInstallation>(invalid).is_err());
    }
    let mut invalid = original;
    invalid["extra"] = json!(true);
    assert!(serde_json::from_value::<AgentSkillInstallation>(invalid).is_err());
}

#[test]
fn skill_reference_keeps_reserved_ids_and_exact_versions() {
    use cma_sandbox_domain::agent_skill_records::valid_reference;

    let valid = |id: &str, version: Option<&str>| {
        valid_reference(&SkillRef {
            source: SkillSource::Ornn,
            id: SkillId(id.into()),
            version: version.map(str::to_owned),
        })
    };
    assert!(valid("A-b_2.", Some("révision 1")));
    assert!(valid("NYXID", Some("v")));
    assert!(valid(&"s".repeat(64), Some(&"é".repeat(128))));
    for id in ["", ".local", "with space", "é", "nyxid", "ornn-agent-manual-cli"] {
        assert!(!valid(id, Some("v")), "{id:?}");
    }
    assert!(!valid(&"s".repeat(65), Some("v")));
    assert!(!valid("skill", None));
    for version in ["", "@next", "\u{00a0}v", "v\u{2003}", "v\u{0085}2"] {
        assert!(!valid("skill", Some(version)), "{version:?}");
    }
    assert!(!valid("skill", Some(&"é".repeat(129))));
}

#[test]
fn catalogue_capacity_counts_distinct_ids_across_all_attempts() {
    use cma_sandbox_domain::agent_skill_records::{skill_count, validate_installations};
    use cma_sandbox_domain::SandboxModelError;

    let reference = |id: &str, version: &str| SkillRef {
        source: SkillSource::Ornn,
        id: SkillId(id.into()),
        version: Some(version.into()),
    };
    let mut work = AgentWorkState::settled("ready".into());
    assert_eq!(skill_count(&work, &[]), 0);

    let profile = [
        reference("shared", "v1"),
        reference("shared", "v2"),
        reference("only-profile", "v1"),
    ];
    let mut duplicate = AgentSkillInstallation::new(reference("shared", "v3"));
    duplicate.status = AgentSkillInstallStatus::Installed;
    let mut only_history = AgentSkillInstallation::new(reference("only-history", "v1"));
    only_history.status = AgentSkillInstallStatus::Failed;
    work.live_skills = vec![duplicate.clone(), only_history, duplicate];
    assert_eq!(skill_count(&work, &profile), 3);

    let mut unicode = AgentSkillInstallation::new(reference("é", "v1"));
    unicode.status = AgentSkillInstallStatus::Failed;
    work.live_skills.push(unicode);
    assert_eq!(skill_count(&work, &[reference("e\u{0301}", "v1")]), 4);

    let mut profile: Vec<_> = (0..32).map(|i| reference(&format!("skill-{i}"), "v1")).collect();
    work.live_skills.clear();
    profile.push(profile[0].clone());
    assert_eq!(skill_count(&work, &profile), 32);
    assert_eq!(validate_installations(&work, &profile), Ok(()));
    profile.push(reference("over-limit", "v1"));
    assert_eq!(skill_count(&work, &profile), 33);
    assert_eq!(
        validate_installations(&work, &profile),
        Err(SandboxModelError::invalid_value("agent.work.live_skills"))
    );
}

#[test]
fn retained_skill_history_checks_attempt_identity_material_and_status() {
    use cma_sandbox_domain::agent_skill_records::{
        skill_operation_id, validate_installations, MAX_ATTEMPTS,
    };
    use cma_sandbox_domain::SandboxModelError;

    let reference = |version: &str| SkillRef {
        source: SkillSource::Ornn,
        id: SkillId("catalogue".into()),
        version: Some(version.into()),
    };
    let archive = |version: &str, hex: &str| ResolvedAgentSkill {
        source: SkillSource::Ornn,
        id: SkillId("catalogue".into()),
        name: Some("catalogue label".into()),
        version: version.into(),
        archive_sha256: hex.repeat(64),
    };
    let older = archive("v1", "a");
    let newer = archive("v2", "b");
    let mut original = AgentWorkState::settled("ready".into());
    original.next_fence = 3;
    let mut installed = AgentSkillInstallation::new(reference("v1"));
    installed.status = AgentSkillInstallStatus::Installed;
    installed.material = Some(older.clone());
    let mut pending = AgentSkillInstallation::new(reference("v2"));
    pending.origin = Some(AgentSkillAdmissionOrigin {
        operation_id: skill_operation_id(1),
        originating_fence: 3,
    });
    pending.previous = Some(older.clone());
    pending.material = Some(newer);
    original.live_skills = vec![installed, pending];
    assert_eq!(validate_installations(&original, &[]), Ok(()));

    let refused = Err(SandboxModelError::invalid_value("agent.work.live_skills"));
    let cases: [fn(&mut AgentSkillInstallation); 9] = [
        |row| row.origin.as_mut().unwrap().operation_id = "install-skill:1".into(),
        |row| row.origin.as_mut().unwrap().originating_fence = 0,
        |row| row.origin.as_mut().unwrap().originating_fence = 4,
        |row| row.preparation_retries = u32::MAX,
        |row| row.previous.as_mut().unwrap().archive_sha256 = "c".repeat(64),
        |row| row.previous = None,
        |row| row.material.as_mut().unwrap().version = "v3".into(),
        |row| row.material.as_mut().unwrap().id = SkillId("elsewhere".into()),
        |row| row.error = Some("pending cannot retain a failure".into()),
    ];
    for (index, change) in cases.into_iter().enumerate() {
        let mut changed = original.clone();
        change(&mut changed.live_skills[1]);
        assert_eq!(validate_installations(&changed, &[]), refused, "{index}");
    }

    let mut changed = original.clone();
    changed.live_skills[0].status = AgentSkillInstallStatus::Pending;
    assert_eq!(validate_installations(&changed, &[]), refused);
    changed.live_skills[0].status = AgentSkillInstallStatus::Installed;
    changed.live_skills[0].material = None;
    assert_eq!(validate_installations(&changed, &[]), refused);

    let mut failed = original.live_skills[1].clone();
    failed.status = AgentSkillInstallStatus::Failed;
    failed.origin = None;
    failed.error = Some("é".repeat(128));
    original.live_skills.resize(MAX_ATTEMPTS, failed.clone());
    original.live_skills[1] = failed.clone();
    assert_eq!(validate_installations(&original, &[]), Ok(()));
    original.live_skills.push(failed);
    assert_eq!(validate_installations(&original, &[]), refused);
    original.live_skills.pop();
    original.live_skills[1].error.as_mut().unwrap().push('a');
    assert_eq!(validate_installations(&original, &[]), refused);
}
