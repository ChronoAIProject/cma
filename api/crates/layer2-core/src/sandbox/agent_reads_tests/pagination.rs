use super::*;

#[tokio::test]
async fn filtered_agent_pages_are_owner_scoped_bounded_and_cursor_stable() {
    let store = Arc::new(InMemorySandboxStore::default());
    insert_hierarchy(
        &store,
        "agt_a",
        "wtr_a",
        "wks_one",
        "sbx_one",
        "owner",
        AgentStatus::Starting,
    )
    .await;
    insert_hierarchy(
        &store,
        "agt_b",
        "wtr_b",
        "wks_one",
        "sbx_one",
        "owner",
        AgentStatus::Failed,
    )
    .await;
    insert_hierarchy(
        &store,
        "agt_c",
        "wtr_c",
        "wks_two",
        "sbx_one",
        "owner",
        AgentStatus::Deleted,
    )
    .await;
    insert_hierarchy(
        &store,
        "agt_d",
        "wtr_d",
        "wks_three",
        "sbx_two",
        "owner",
        AgentStatus::Failed,
    )
    .await;
    insert_hierarchy(
        &store,
        "agt_foreign",
        "wtr_foreign",
        "wks_foreign",
        "sbx_foreign",
        "other",
        AgentStatus::Starting,
    )
    .await;
    let reads = service(store);
    let owner = caller("owner", true);

    let first = reads
        .list(
            &owner,
            &AgentListQuery::default(),
            &PageRequest::new(2, None).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        first
            .items
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        ["agt_a", "agt_b"]
    );
    assert_eq!(first.next.as_deref(), Some("agt_b"));
    let second = reads
        .list(
            &owner,
            &AgentListQuery::default(),
            &PageRequest::new(2, first.next).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        second
            .items
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        ["agt_c", "agt_d"]
    );
    assert_eq!(second.next, None);

    let sandbox_rows = reads
        .list(
            &owner,
            &AgentListQuery {
                sandbox_id: Some(SandboxId("sbx_one".into())),
                ..AgentListQuery::default()
            },
            &PageRequest::default(),
        )
        .await
        .unwrap();
    assert_eq!(sandbox_rows.items.len(), 3);
    let workspace_rows = reads
        .list(
            &owner,
            &AgentListQuery {
                workspace_id: Some(WorkspaceId("wks_one".into())),
                ..AgentListQuery::default()
            },
            &PageRequest::default(),
        )
        .await
        .unwrap();
    assert_eq!(workspace_rows.items.len(), 2);
    let failed = reads
        .list(
            &owner,
            &AgentListQuery {
                status: Some(AgentStatus::Failed),
                ..AgentListQuery::default()
            },
            &PageRequest::default(),
        )
        .await
        .unwrap();
    assert_eq!(
        failed
            .items
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        ["agt_b", "agt_d"]
    );
}

#[tokio::test]
async fn complete_log_reads_cross_the_store_page_boundary() {
    let store = Arc::new(InMemorySandboxStore::default());
    let agent = insert_hierarchy(
        &store,
        "agt_long",
        "wtr_long",
        "wks_long",
        "sbx_long",
        "owner",
        AgentStatus::Starting,
    )
    .await;
    let kinds = (0..205)
        .map(|index| AgentLogKind::ModeChanged {
            mode: format!("mode-{index}"),
        })
        .collect();
    let agent = replace_history(&store, agent, kinds, None, None, None).await;
    let page = service(store)
        .log(&caller("owner", true), &agent.id, 199, 7)
        .await
        .unwrap();
    assert_eq!(page.len(), 7);
    assert_eq!(page.first().unwrap().seq, 200);
    assert_eq!(page.last().unwrap().seq, 206);
}

#[tokio::test]
async fn list_and_log_reject_unbounded_page_sizes() {
    let store = Arc::new(InMemorySandboxStore::default());
    let agent = insert_hierarchy(
        &store,
        "agt_bounds",
        "wtr_bounds",
        "wks_bounds",
        "sbx_bounds",
        "owner",
        AgentStatus::Starting,
    )
    .await;
    let reads = service(store);
    assert_eq!(
        reads
            .list(
                &caller("owner", true),
                &AgentListQuery::default(),
                &PageRequest {
                    limit: 0,
                    cursor: None,
                },
            )
            .await,
        Err(AgentReadError::InvalidPage)
    );
    assert_eq!(
        reads.log(&caller("owner", true), &agent.id, 0, 201).await,
        Err(AgentReadError::InvalidPage)
    );
}
