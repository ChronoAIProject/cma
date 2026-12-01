use super::*;

pub(super) async fn position(f: &mut Fixture, operation: MajorOpKind, effect: AgentEffect) {
    if operation == MajorOpKind::StopAgent {
        assert_eq!(effect, AgentEffect::CloseProcess);
        assert_eq!(f.agent.status, AgentStatus::Stopping);
        return;
    }

    assert_eq!(operation, MajorOpKind::DeleteAgent);
    let mut stopped = fixture::stop_publication(&f.agent, MINUTE);
    stopped
        .agent
        .work
        .receipts
        .push(fixture::close_receipt(&f.agent, MINUTE));
    f.store.commit_agent_work(stopped.clone()).await.unwrap();
    let deleting = f
        .store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&stopped.agent),
            requested_at: MINUTE.into(),
        })
        .await
        .unwrap()
        .into_agent();
    assert_eq!(deleting.id, f.agent.id);
    f.agent = f.claim(MINUTE).await;
    assert_eq!(f.agent.status, AgentStatus::Deleting);
    assert_eq!(
        f.agent.operation_lease().unwrap().op_kind,
        MajorOpKind::DeleteAgent
    );
    if effect == AgentEffect::CloseProcess {
        return;
    }

    let mut worktree = f
        .store
        .get_worktree(&f.agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    worktree.transition(WorktreeStatus::Removing).unwrap();
    replace_worktree_fixture(&f.store, &worktree).await;
    if effect == AgentEffect::RemoveHome {
        assert!(!f
            .agent
            .work
            .receipts
            .iter()
            .any(|receipt| receipt.effect == AgentEffect::RemoveHome));
        return;
    }

    assert_eq!(effect, AgentEffect::RemoveWorktree);
    let lease = f.agent.operation_lease().unwrap();
    f.agent.work.receipts.push(AgentWorkReceipt {
        effect: AgentEffect::RemoveHome,
        operation_id: lease
            .effect_keys(f.agent.id.as_str())
            .supervisor_operation_key("remove_home")
            .to_string(),
        request_sha256: "b".repeat(64),
        completed_at: MINUTE.into(),
    });
    replace_agent_fixture(&f.store, &f.agent).await;
}
