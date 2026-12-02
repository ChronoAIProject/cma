use super::*;

#[derive(Debug, PartialEq)]
pub(super) struct PhaseCSnapshot {
    pub(super) parent: Document,
    pub(super) workspaces: Vec<Document>,
    pub(super) events: Vec<layer2_core::sandbox::SandboxEvent>,
}

impl PhaseCSnapshot {
    pub(super) async fn read(
        store: &MongoSandboxStore,
        database: &mongodb::Database,
        ctx: &OperationContext,
    ) -> Self {
        use futures_util::TryStreamExt as _;

        let parent = database
            .collection::<Document>("sandboxes")
            .find_one(doc! {"_id": ctx.sandbox_id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let workspaces = database
            .collection::<Document>("workspaces")
            .find(doc! {"sandbox_id": ctx.sandbox_id.as_str()})
            .sort(doc! {"_id": 1})
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap();
        let events = store.sandbox_events(&ctx.sandbox_id, 0, 20).await.unwrap();
        Self {
            parent,
            workspaces,
            events,
        }
    }
}

pub(super) fn assert_publication_events(
    events: &[layer2_core::sandbox::SandboxEvent],
    id: &WorkspaceId,
) {
    let mut created = Vec::new();
    let mut ready = Vec::new();
    let mut activated = Vec::new();
    for event in events {
        match &event.kind {
            SandboxEventKind::WorkspaceCreated { workspace_id } => {
                assert_eq!(workspace_id, id);
                created.push(event.seq);
            }
            SandboxEventKind::WorkspaceReady { workspace_id, .. } => {
                assert_eq!(workspace_id, id);
                ready.push(event.seq);
            }
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Provisioning,
                to: SandboxStatus::Active,
            } => activated.push(event.seq),
            _ => {}
        }
    }
    assert_eq!(created.len(), 1);
    assert_eq!(ready.len(), 1);
    assert_eq!(activated.len(), 1);
    assert!(created[0] < ready[0] && ready[0] < activated[0]);
}
