use super::*;
use crate::sandbox::agent_worker_tests::skill_material_tests::{
    attach_scoped_mutation_faults, install_skill_key, runtime_skill,
};
use layer2_core::sandbox::AgentSkillInstallStatus;
use layer2_core::{Authorization, Caller, Capability};

#[tokio::test]
async fn ledger_hold_live_skill_keeps_material_pending_until_success() {
    let skills = ScriptedSkills::new([Ok(vec![]), Ok(vec![runtime_skill("7.0", 'a', "archive")])]);
    skills.locators.lock().unwrap().extend([
        vec![runtime_skill("7.0", 'a', "archive").source_url],
        vec![runtime_skill("7.0", 'a', "archive").source_url],
    ]);
    let (mut h, placement, owner) = Harness::with_scoped_startup(skills.clone()).await;
    let faults = attach_scoped_mutation_faults(&mut h, skills, owner);
    let initial = h.admit("ledger-skill", vec![]).await;
    placement.set_parent(initial.id.clone(), initial.sandbox_id.clone());
    let ready = h.drive_ready(&initial.id).await;
    let service = AgentOperationService::new(h.store.clone(), h.registry.clone());
    let admitted = service
        .install_skill(
            &Caller::new(
                ready.owner.clone(),
                Authorization::new([Capability::UseOwnSandboxes]),
            ),
            &ready.id,
            SkillRef {
                source: SkillSource::Ornn,
                id: SkillId::new("research"),
                version: Some("7.0".into()),
            },
        )
        .await
        .unwrap();
    let operation = install_skill_key(&admitted);
    let mut at = SystemTime::now();
    let mut material = None;
    for delay in [30, 60] {
        faults.refuse_skill(AdapterError::RuntimeLedgerHold(
            "synthetic runtime hold".into(),
        ));
        assert!(h.worker.run_one(&initial.id, at).await.unwrap());
        let held = h.stored(&initial.id).await;
        assert_eq!(install_skill_key(&held), operation);
        assert_eq!(
            held.work.live_skills[0].status,
            AgentSkillInstallStatus::Pending
        );
        assert!(held.work.live_skills[0].material.is_some());
        assert_eq!(held.work.live_skills[0].preparation_retries, 0);
        if let Some(expected) = &material {
            assert_eq!(&held.work.live_skills[0].material, expected);
        }
        material = Some(held.work.live_skills[0].material.clone());
        assert_eq!(
            layer2_core::seconds_from_rfc3339(&held.work.ready_at).unwrap()
                - layer2_core::seconds_from_rfc3339(&held.updated_at).unwrap(),
            delay
        );
        assert!(held.work.lease.is_none());
        at = due(&held);
    }
    assert!(h.worker.run_one(&initial.id, at).await.unwrap());
    let installed = h.stored(&initial.id).await;
    assert!(installed.work.is_settled());
    assert_eq!(installed.work.attempts, 0);
    assert_eq!(
        installed.work.live_skills[0].status,
        AgentSkillInstallStatus::Installed
    );
}
