use layer2_core::sandbox::workspace_archive::{WorkspaceArchiveReadStore, MAX_ARCHIVE_WORKTREES};

use crate::store::{workspaces::workspace_document, worktrees::worktree_document};

use super::*;

#[tokio::test]
#[ignore = "requires the disposable MongoDB replica contract runner"]
async fn workspace_archive_projection_reads_only_selected_roots_with_lookahead() {
    let (client, name) = database("workspace_archive").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let result = projection_cases(&store).await;
    client.database(&name).drop().await.unwrap();
    result.unwrap();
}

async fn projection_cases(store: &MongoSandboxStore) -> Result<(), SandboxStoreError> {
    let parent = sandbox("sbx_archive_projection");
    let workspace = ready_workspace(&parent, "wks_archive", "project");
    let sibling = ready_workspace(&parent, "wks_sibling", "sibling");
    assert!(store.read_source_snapshot(&workspace.id).await?.is_none());
    store.create_sandbox(parent.clone()).await?;
    for record in [&workspace, &sibling] {
        store
            .workspaces
            .insert_one(workspace_document(record)?)
            .await
            .unwrap();
    }
    let mut tree = Worktree {
        id: WorktreeId::generate(),
        workspace_id: sibling.id.clone(),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        name: "wt-1".into(),
        path: format!("{}/.worktrees/wt-1", sibling.path),
        branch: "cma/wt-1".into(),
        base_commit: "a".repeat(40),
        status: WorktreeStatus::Ready,
        agent_id: None,
        revision: 1,
    };
    store
        .worktrees
        .insert_one(worktree_document(&tree)?)
        .await
        .unwrap();
    tree.workspace_id = workspace.id.clone();
    tree.name = "wt-999".into();
    tree.path = format!("{}/.worktrees/{}", workspace.path, tree.name);
    tree.branch = format!("cma/{}", tree.name);
    tree.id = WorktreeId::generate();
    tree.status = WorktreeStatus::Removed;
    store
        .worktrees
        .insert_one(worktree_document(&tree)?)
        .await
        .unwrap();

    let empty = store.read_source_snapshot(&workspace.id).await?.unwrap();
    assert_eq!(empty.sandbox, parent);
    assert_eq!(empty.workspace, workspace);
    assert!(empty.worktrees.is_empty());
    assert_eq!(store.agents.count_documents(doc! {}).await.unwrap(), 0);

    let mut docs = Vec::new();
    tree.status = WorktreeStatus::Ready;
    for index in 1..=MAX_ARCHIVE_WORKTREES + 2 {
        tree.id = WorktreeId::generate();
        tree.name = format!("wt-{index:03}");
        tree.path = format!("{}/.worktrees/{}", workspace.path, tree.name);
        tree.branch = format!("cma/{}", tree.name);
        docs.push(worktree_document(&tree)?);
    }
    store.worktrees.insert_many(docs).await.unwrap();
    let bounded = store.read_source_snapshot(&workspace.id).await?.unwrap();
    assert_eq!(bounded.worktrees.len(), MAX_ARCHIVE_WORKTREES + 1);
    assert!(bounded
        .worktrees
        .iter()
        .all(|row| row.workspace_id == workspace.id && row.status == WorktreeStatus::Ready));
    assert_eq!(bounded.worktrees.last().unwrap().name, "wt-065");
    assert_eq!(bounded.sandbox, parent);
    assert_eq!(bounded.workspace, workspace);

    store
        .worktrees
        .update_one(
            doc! { "_id": bounded.worktrees[0].id.as_str() },
            doc! { "$set": { "status": "removed" } },
        )
        .await
        .unwrap();
    assert!(matches!(
        store.read_source_snapshot(&workspace.id).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    Ok(())
}
