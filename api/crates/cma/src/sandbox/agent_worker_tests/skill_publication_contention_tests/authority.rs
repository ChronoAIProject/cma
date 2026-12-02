use super::*;

#[tokio::test(start_paused = true)]
async fn expired_skill_claim_is_not_published_or_reinstalled() {
    let mut fixture = ScopedSkillFixture::new().await;
    fixture.harness.backend.record_install_skill_requests();
    let store = fixture.inject(Fault::Abort(Change::Expire));
    let ScopedSkillFixture {
        harness: h,
        pending,
        owner,
        ..
    } = fixture;
    let result = h.worker.run_one(&pending.id, h.now).await;
    assert_eq!(result, Err(SandboxStoreError::Conflict));
    assert_eq!(attempts(&store), 1);
    assert_eq!(h.backend.install_skill_requests().len(), 1);
    let saved = h.stored(&pending.id).await;
    let lease = saved
        .work
        .lease
        .as_ref()
        .expect("the original claim is retained");
    assert_eq!(lease.holder, owner.instance_id);
    assert_eq!(lease.fence, pending.work.next_fence);
    assert_eq!(
        lease.expires_at,
        rfc3339_at(h.now + Duration::from_secs(30))
    );
    assert_eq!(
        saved.work.live_skills[0].status,
        AgentSkillInstallStatus::Pending
    );
}

#[tokio::test]
async fn skill_completion_keeps_original_owner_epoch() {
    for change in [Change::None, Change::OwnerReplacement] {
        let mut fixture = ScopedSkillFixture::new().await;
        fixture.harness.backend.record_install_skill_requests();
        let store = fixture.inject(Fault::Abort(change));
        let ScopedSkillFixture {
            harness: h,
            pending,
            ..
        } = fixture;
        let result = h.worker.run_one(&pending.id, h.now).await;
        let replaced = matches!(change, Change::OwnerReplacement);
        if replaced {
            assert!(result.is_err(), "{result:?}");
        } else {
            assert_eq!(result, Ok(true));
        }
        assert_eq!(attempts(&store), if replaced { 1 } else { 2 });
        assert_eq!(h.backend.install_skill_requests().len(), 1);
        assert_eq!(
            h.stored(&pending.id).await.work.live_skills[0].status,
            if replaced {
                AgentSkillInstallStatus::Pending
            } else {
                AgentSkillInstallStatus::Installed
            }
        );
    }
}

#[tokio::test]
async fn skill_dispatch_refuses_parent_changes_after_material_pin() {
    for change in [
        Change::ParentRuntime,
        Change::ParentPause,
        Change::Workspace,
        Change::Worktree,
    ] {
        let mut fixture = ScopedSkillFixture::new().await;
        fixture.harness.backend.record_install_skill_requests();
        // Change the durable parent after recovering the runtime and pinning
        // material, before the worker can dispatch the typed request.
        let store = fixture.inject(Fault::AfterPin(change));
        let ScopedSkillFixture {
            harness: h,
            pending,
            ..
        } = fixture;
        let result = h.worker.run_one(&pending.id, h.now).await;
        assert_eq!(h.backend.install_skill_requests().len(), 0, "{change:?}");
        assert_eq!(result, Err(SandboxStoreError::Conflict), "{change:?}");
        assert_eq!(attempts(&store), 0, "{change:?}");
        assert_eq!(
            h.stored(&pending.id).await.work.live_skills[0].status,
            AgentSkillInstallStatus::Pending
        );
    }
}
