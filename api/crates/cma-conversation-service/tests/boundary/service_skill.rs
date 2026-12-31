#[test]
fn skill_admission_keeps_retry_and_upgrade_order() {
    use cma_conversation_service::service_skill::rules::{
        first_skill_reference, pending_skill_reference, same_skill, skill_plan, Skill, SkillHistory,
        SkillPlan,
    };
    use cma_sandbox_domain::{agent_skill_status::AgentSkillInstallStatus, profiles::SkillSource};
    let first = Skill {
        id: "research",
        source: SkillSource::Ornn,
        version: Some("1"),
    };
    let second = Skill {
        version: Some("2"),
        ..first
    };
    assert_eq!(
        first_skill_reference("research", &[first, second]).and_then(|found| found.version),
        Some("1")
    );
    assert!(first_skill_reference("diagram", &[first, second]).is_none());
    assert!(pending_skill_reference(Some((first, AgentSkillInstallStatus::Installed))).is_none());
    assert_eq!(
        pending_skill_reference(Some((second, AgentSkillInstallStatus::Pending)))
            .and_then(|found| found.version),
        Some("2")
    );
    assert!(!same_skill(first, second));
    assert!(same_skill(first, first));
    let clean = SkillHistory {
        pending: None,
        installed: None,
        first_attempt: None,
        profile: None,
        distinct: 31,
        attempts: 127,
        idle: true,
    };
    let full = SkillHistory {
        attempts: 128,
        distinct: 32,
        ..clean
    };
    assert!(skill_plan(first, clean, false) == SkillPlan::Admit);
    assert!(skill_plan(first, full, true) == SkillPlan::Capacity);
    assert!(
        skill_plan(
            first,
            SkillHistory {
                attempts: 128,
                ..clean
            },
            true
        ) == SkillPlan::HistoryFull
    );
    assert!(
        skill_plan(
            first,
            SkillHistory {
                pending: Some(first),
                idle: false,
                ..full
            },
            false
        ) == SkillPlan::Current
    );
    assert!(
        skill_plan(
            second,
            SkillHistory {
                installed: Some(first),
                idle: false,
                ..clean
            },
            false
        ) == SkillPlan::UpgradeDisabled
    );
    assert!(
        skill_plan(
            second,
            SkillHistory {
                installed: Some(first),
                idle: false,
                ..clean
            },
            true
        ) == SkillPlan::Busy
    );
    assert!(
        skill_plan(
            first,
            SkillHistory {
                installed: Some(first),
                ..full
            },
            false
        ) == SkillPlan::Current
    );
    assert!(
        skill_plan(
            second,
            SkillHistory {
                installed: Some(first),
                distinct: 32,
                ..clean
            },
            true
        ) == SkillPlan::Admit
    );
    assert!(
        skill_plan(
            second,
            SkillHistory {
                first_attempt: Some(first),
                ..clean
            },
            true
        ) == SkillPlan::FailedBefore
    );
    assert!(
        skill_plan(
            first,
            SkillHistory {
                first_attempt: Some(first),
                ..full
            },
            false
        ) == SkillPlan::Current
    );
    assert!(
        skill_plan(
            first,
            SkillHistory {
                profile: Some("research"),
                ..clean
            },
            false
        ) == SkillPlan::MissingMaterial
    );
}
