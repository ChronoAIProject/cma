use super::*;

#[tokio::test]
async fn projections_refuse_absent_frozen_grants_before_reading_runtime_state() {
    let store = Arc::new(InMemorySandboxStore::default());
    store
        .create_sandbox(sandbox("sbx_ungranted", "owner"))
        .await
        .unwrap();
    store
        .create_workspace(workspace("wks_ungranted", "sbx_ungranted", "owner"))
        .await
        .unwrap();
    let mut ungranted = agent(
        "agt_ungranted",
        "wtr_ungranted",
        "wks_ungranted",
        "sbx_ungranted",
        "owner",
        AgentStatus::Starting,
    );
    ungranted.capabilities = RuntimeCapabilities::default();
    insert_agent(
        &store,
        ungranted.clone(),
        worktree(
            "wtr_ungranted",
            "wks_ungranted",
            "sbx_ungranted",
            "agt_ungranted",
            "owner",
        ),
    )
    .await;
    let resources = Arc::new(StubResources::reporting(SandboxResourceReading::default()));
    let reads = AgentReadService::new(store, resources.clone());

    for error in [
        reads
            .transcript(&caller("owner", true), &ungranted.id)
            .await
            .unwrap_err(),
        reads
            .usage(&caller("owner", true), &ungranted.id)
            .await
            .unwrap_err(),
        reads
            .resources(&caller("owner", true), &ungranted.id)
            .await
            .unwrap_err(),
    ] {
        assert!(matches!(
            error,
            AgentReadError::CapabilityUnsupported { .. }
        ));
    }
    assert!(resources.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn reads_require_owner_authority_and_hide_foreign_agents() {
    let store = Arc::new(InMemorySandboxStore::default());
    let agent = insert_hierarchy(
        &store,
        "agt_owned",
        "wtr_owned",
        "wks_owned",
        "sbx_owned",
        "owner",
        AgentStatus::Starting,
    )
    .await;
    let reads = service(store);
    let lineage = reads
        .lineage(&caller("owner", true), &agent.id)
        .await
        .unwrap();
    assert_eq!(lineage.agent.id, agent.id);
    assert_eq!(lineage.worktree.id, agent.worktree_id);
    assert_eq!(lineage.workspace.id, agent.workspace_id);
    assert_eq!(lineage.sandbox.id, agent.sandbox_id);
    assert_eq!(
        reads.read(&caller("owner", false), &agent.id).await,
        Err(AgentReadError::Forbidden)
    );
    assert_eq!(
        reads.read(&caller("other", true), &agent.id).await,
        Err(AgentReadError::NotFound)
    );
    assert_eq!(
        reads
            .read(&caller("owner", true), &AgentId("agt_missing".into()))
            .await,
        Err(AgentReadError::NotFound)
    );
}

#[tokio::test]
async fn every_parent_identity_mismatch_fails_closed() {
    #[derive(Clone, Copy)]
    enum Fault {
        MissingWorktree,
        WorktreeWorkspace,
        WorktreeSandbox,
        WorktreeOwner,
        WorktreeAgent,
        MissingWorkspace,
        WorkspaceSandbox,
        WorkspaceOwner,
        MissingSandbox,
        SandboxOwner,
    }

    for fault in [
        Fault::MissingWorktree,
        Fault::WorktreeWorkspace,
        Fault::WorktreeSandbox,
        Fault::WorktreeOwner,
        Fault::WorktreeAgent,
        Fault::MissingWorkspace,
        Fault::WorkspaceSandbox,
        Fault::WorkspaceOwner,
        Fault::MissingSandbox,
        Fault::SandboxOwner,
    ] {
        let store = Arc::new(InMemorySandboxStore::default());
        let mut sandbox = sandbox("sbx_lineage", "owner");
        let mut workspace = workspace("wks_lineage", "sbx_lineage", "owner");
        let mut worktree = worktree(
            "wtr_lineage",
            "wks_lineage",
            "sbx_lineage",
            "agt_lineage",
            "owner",
        );
        match fault {
            Fault::WorktreeWorkspace => worktree.workspace_id = WorkspaceId("wrong".into()),
            Fault::WorktreeSandbox => worktree.sandbox_id = SandboxId("wrong".into()),
            Fault::WorktreeOwner => worktree.owner = SubjectId::new("other"),
            Fault::WorktreeAgent => worktree.agent_id = Some(AgentId("wrong".into())),
            Fault::WorkspaceSandbox => workspace.sandbox_id = SandboxId("wrong".into()),
            Fault::WorkspaceOwner => workspace.owner = SubjectId::new("other"),
            Fault::SandboxOwner => sandbox.owner = SubjectId::new("other"),
            _ => {}
        }
        if !matches!(fault, Fault::MissingSandbox) {
            store.create_sandbox(sandbox).await.unwrap();
        }
        if !matches!(fault, Fault::MissingWorkspace) {
            store.create_workspace(workspace).await.unwrap();
        }
        if !matches!(fault, Fault::MissingWorktree) {
            store.create_worktree(worktree).await.unwrap();
        }
        let agent = agent(
            "agt_lineage",
            "wtr_lineage",
            "wks_lineage",
            "sbx_lineage",
            "owner",
            AgentStatus::Starting,
        );
        store.create_agent(agent.clone()).await.unwrap();
        store
            .append_agent_log(
                &agent.id,
                NOW.into(),
                AgentLogKind::Created {
                    workspace_id: agent.workspace_id.clone(),
                    worktree_id: agent.worktree_id.clone(),
                },
            )
            .await
            .unwrap();
        assert!(matches!(
            service(store.clone())
                .read(&caller("owner", true), &agent.id)
                .await,
            Err(AgentReadError::Corrupt(_))
        ));
        assert!(matches!(
            service(store)
                .list(
                    &caller("owner", true),
                    &AgentListQuery::default(),
                    &PageRequest::default(),
                )
                .await,
            Err(AgentReadError::Corrupt(_))
        ));
    }
}

#[tokio::test]
async fn resource_readings_are_explicitly_attributed_to_the_parent_sandbox() {
    let store = Arc::new(InMemorySandboxStore::default());
    let agent = insert_hierarchy(
        &store,
        "agt_resources",
        "wtr_resources",
        "wks_resources",
        "sbx_resources",
        "owner",
        AgentStatus::Starting,
    )
    .await;
    let expected = SandboxResourceReading {
        uptime_ms: 99,
        cpu_usage_usec: Some(7),
        memory_bytes_used: Some(8),
        ..SandboxResourceReading::default()
    };
    let resources = Arc::new(StubResources::reporting(expected.clone()));
    let reads = AgentReadService::new(store, resources.clone());
    let reading = reads
        .resources(&caller("owner", true), &agent.id)
        .await
        .unwrap();
    assert_eq!(reading.agent_id, agent.id);
    assert_eq!(reading.sandbox_id.as_str(), "sbx_resources");
    assert_eq!(reading.reading, expected);
    assert_eq!(
        resources.seen.lock().unwrap().as_slice(),
        &[SandboxId("sbx_resources".into())]
    );

    *resources.response.lock().unwrap() = Err(SandboxResourceReadError::Unsupported(
        "runtime capability absent".into(),
    ));
    assert!(matches!(
        reads.resources(&caller("owner", true), &agent.id).await,
        Err(AgentReadError::ResourcesUnsupported(_))
    ));
}

#[test]
fn read_errors_have_stable_codes() {
    assert_eq!(AgentReadError::Forbidden.code(), "forbidden");
    assert_eq!(AgentReadError::NotFound.code(), "agent_not_found");
    assert_eq!(AgentReadError::InvalidPage.code(), "invalid_page");
    assert_eq!(
        AgentReadError::CapabilityUnsupported {
            capability: RuntimeCapability::Usage,
        }
        .code(),
        "agent_capability_unsupported"
    );
    assert_eq!(
        AgentReadError::ResourcesUnsupported(String::new()).code(),
        "agent_resources_unsupported"
    );
    assert_eq!(
        AgentReadError::Corrupt(String::new()).code(),
        "stored_agent_corrupt"
    );
    assert_eq!(
        AgentReadError::Unavailable(String::new()).code(),
        "agent_read_unavailable"
    );
}
