use super::super::skill_material_tests::MutationFaults;
use super::*;

#[tokio::test]
async fn skill_claim_refuses_foreign_agent_or_sandbox_before_install() {
    for fault in [Fault::ForeignClaimAgent, Fault::ForeignClaimSandbox] {
        let mut fixture = ScopedSkillFixture::new().await;
        fixture.harness.backend.record_install_skill_requests();
        let previous_resolutions = fixture.resolver.calls.load(Ordering::SeqCst);
        let store = fixture.inject(fault);
        let h = &fixture.harness;

        assert_eq!(
            h.worker.run_one(&fixture.pending.id, h.now).await,
            Err(SandboxStoreError::InvalidTransaction(
                "Agent skill claim returned different custody",
            )),
            "{fault:?}"
        );
        assert_eq!(
            fixture.resolver.calls.load(Ordering::SeqCst),
            previous_resolutions
        );
        assert!(h.backend.install_skill_requests().is_empty());
        assert_eq!(attempts(&store), 0);
    }
}

#[tokio::test]
async fn skill_result_retries_only_publication_after_success() {
    completed_result(false).await;
}

#[tokio::test]
async fn skill_result_retries_only_publication_after_rejection() {
    completed_result(true).await;
}

async fn completed_result(rejected: bool) {
    for change in [
        Change::None,
        Change::Title,
        Change::PreferenceTitle,
        Change::Log,
        Change::WorktreeRevision,
    ] {
        let mut fixture = ScopedSkillFixture::new().await;
        fixture.harness.backend.record_install_skill_requests();
        let faults = MutationFaults::new(fixture.harness.adapter.clone());
        if rejected {
            faults.refuse_skill(AdapterError::Rejected("skill refused".into()));
        }
        fixture.harness.adapter = faults.clone();
        let store = fixture.inject(Fault::Abort(change));
        let ScopedSkillFixture {
            harness: h,
            resolver: skills,
            pending,
            ..
        } = fixture;
        let result = h.worker.run_one(&pending.id, h.now).await;
        assert_eq!(
            h.backend.install_skill_requests().len() + faults.refused_skills.lock().unwrap().len(),
            1
        );
        assert!(result.unwrap());
        let saved = h.stored(&pending.id).await;
        assert_eq!(attempts(&store), 2, "{change:?} rejected={rejected}");
        assert_eq!(saved.status, AgentStatus::Ready);
        assert!(saved.work.is_settled());
        assert!(saved.work.lease.is_none());
        assert_eq!(
            saved.work.live_skills[0].status,
            if rejected {
                AgentSkillInstallStatus::Failed
            } else {
                AgentSkillInstallStatus::Installed
            }
        );
        assert_eq!(
            saved.work.live_skills[0].material.as_ref().unwrap().version,
            "7.0"
        );
        assert_eq!(
            saved.work.live_skills[0].error.as_deref(),
            if rejected {
                Some("runtime_skill_install_rejected")
            } else {
                None
            }
        );
        assert_eq!(saved.profile, pending.profile);
        assert_eq!(saved.work.receipts, pending.work.receipts);
        assert_eq!(
            skills.calls.load(Ordering::SeqCst),
            2,
            "one initial resolution and one live-skill resolution"
        );
        assert_eq!(
            h.backend.install_skill_requests().len() + faults.refused_skills.lock().unwrap().len(),
            1
        );
        preserves_metadata(&h, &pending.id, change).await;
        let logs = h.store.agent_log(&pending.id, 0, 100).await.unwrap();
        assert_eq!(
            logs.iter()
                .filter(|entry| matches!(
                    entry.kind,
                    AgentLogKind::SkillInstallationChanged {
                        status: AgentSkillInstallStatus::Installed
                            | AgentSkillInstallStatus::Failed,
                        ..
                    }
                ))
                .count(),
            1
        );
    }
}

#[tokio::test]
async fn skill_result_refuses_changed_intent_claim_or_parent_after_native_effect() {
    for &change in INCOMPATIBLE {
        let mut fixture = ScopedSkillFixture::new().await;
        fixture.harness.backend.record_install_skill_requests();
        let store = fixture.inject(Fault::Abort(change));
        let ScopedSkillFixture {
            harness: h,
            pending,
            ..
        } = fixture;
        let result = h.worker.run_one(&pending.id, h.now).await;
        assert!(
            matches!(result, Err(SandboxStoreError::Conflict)),
            "{change:?}: {result:?}"
        );
        assert_eq!(attempts(&store), 1, "{change:?}");
        assert_eq!(h.backend.install_skill_requests().len(), 1, "{change:?}");
        let saved = h.stored(&pending.id).await;
        let installation = &saved.work.live_skills[0];
        if matches!(change, Change::Stop | Change::Delete) {
            // Stop owns cancellation even when the native install succeeded.
            // A late publication must preserve its durable refusal reason.
            assert_eq!(installation.status, AgentSkillInstallStatus::Failed);
            assert_eq!(
                installation.error.as_deref(),
                Some("agent_stopped_before_skill_confirmation")
            );
            if matches!(change, Change::Stop) {
                assert_eq!(saved.requested_stop_reason, Some(AgentStopReason::Owner));
            } else {
                assert_eq!(saved.stop_reason, Some(AgentStopReason::Owner));
                assert_eq!(saved.status, AgentStatus::Deleting);
            }
            assert!(saved.work.pending_skill().is_none());
        } else {
            assert_eq!(
                installation.status,
                AgentSkillInstallStatus::Pending,
                "{change:?}"
            );
            assert!(installation.error.is_none(), "{change:?}");
        }
        let logs = h.store.agent_log(&pending.id, 0, 100).await.unwrap();
        assert!(
            !logs.iter().any(|entry| matches!(
                entry.kind,
                AgentLogKind::SkillInstallationChanged {
                    status: AgentSkillInstallStatus::Installed,
                    ..
                }
            )),
            "{change:?}: refused publication must not confirm installation"
        );
    }
}

#[tokio::test]
async fn skill_result_abort_budget_never_repeats_install() {
    let mut fixture = ScopedSkillFixture::new().await;
    fixture.harness.backend.record_install_skill_requests();
    let store = fixture.inject(Fault::AlwaysAbort);
    let mut expected_claim = fixture.pending.work.clone();
    expected_claim
        .claim_skill(
            fixture.owner.instance_id.clone(),
            &rfc3339_at(fixture.harness.now),
            rfc3339_at(fixture.harness.now + Duration::from_secs(30)),
        )
        .unwrap();
    let ScopedSkillFixture {
        harness: h,
        pending,
        ..
    } = fixture;
    let result = h.worker.run_one(&pending.id, h.now).await;
    assert!(matches!(result, Err(SandboxStoreError::Conflict)));
    assert_eq!(h.backend.install_skill_requests().len(), 1);
    assert_eq!(attempts(&store), 8);
    let saved = h.stored(&pending.id).await;
    assert_eq!(saved.work.lease, expected_claim.lease);
    assert_eq!(
        saved.work.live_skills[0].origin,
        pending.work.live_skills[0].origin
    );
    assert_eq!(
        saved.work.live_skills[0].status,
        AgentSkillInstallStatus::Pending
    );
}

#[tokio::test]
async fn skill_result_unknown_commit_is_not_replayed() {
    for fault in [
        Fault::Unavailable,
        Fault::CommittedUnavailable,
        Fault::ReadbackUnavailable,
    ] {
        let mut fixture = ScopedSkillFixture::new().await;
        fixture.harness.backend.record_install_skill_requests();
        let store = fixture.inject(fault);
        let ScopedSkillFixture {
            harness: h,
            pending,
            ..
        } = fixture;
        let result = h.worker.run_one(&pending.id, h.now).await;
        assert!(
            matches!(result, Err(SandboxStoreError::Unavailable(_))),
            "{fault:?}: {result:?}"
        );
        assert_eq!(attempts(&store), 1);
        assert_eq!(h.backend.install_skill_requests().len(), 1);
        let saved = h.stored(&pending.id).await;
        assert_eq!(
            saved.work.live_skills[0].status,
            if matches!(fault, Fault::CommittedUnavailable) {
                AgentSkillInstallStatus::Installed
            } else {
                AgentSkillInstallStatus::Pending
            }
        );
    }
}

#[tokio::test]
async fn skill_result_store_receipt_recovery_does_not_repeat_publication_or_install() {
    let mut fixture = ScopedSkillFixture::new().await;
    fixture.harness.backend.record_install_skill_requests();
    let store = fixture.inject(Fault::Reconciled);
    let ScopedSkillFixture {
        harness: h,
        pending,
        ..
    } = fixture;
    assert!(h.worker.run_one(&pending.id, h.now).await.unwrap());
    assert_eq!(attempts(&store), 1);
    assert_eq!(h.backend.install_skill_requests().len(), 1);
    assert_eq!(
        h.stored(&pending.id).await.work.live_skills[0].status,
        AgentSkillInstallStatus::Installed
    );
    assert!(!h
        .worker
        .run_one(&pending.id, h.now + Duration::from_secs(31))
        .await
        .unwrap());
    assert_eq!(h.backend.install_skill_requests().len(), 1);
}
