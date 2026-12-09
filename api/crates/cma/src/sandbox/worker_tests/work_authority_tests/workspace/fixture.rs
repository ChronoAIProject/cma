use super::*;

pub(super) struct PreparedWorkspace {
    pub(super) workspace: Workspace,
    pub(super) parent: Sandbox,
    pub(super) homes: Arc<home_tests::Homes>,
    pub(super) database: Database,
    pub(super) store: Arc<MongoSandboxStore>,
}

impl PreparedWorkspace {
    pub(super) async fn read(&self) -> Workspace {
        self.store
            .get_workspace(&self.workspace.id)
            .await
            .unwrap()
            .unwrap()
    }

    pub(super) async fn read_claim(&self) -> Workspace {
        let row = self
            .database
            .collection::<mongodb::bson::Document>("workspaces")
            .find_one(doc! {"_id": self.workspace.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let mut workspace: Workspace =
            mongodb::bson::deserialize_from_document(row.get_document("record").unwrap().clone())
                .unwrap();
        assert_eq!(workspace.id, self.workspace.id);
        assert_eq!(workspace.sandbox_id, self.parent.id);
        assert_eq!(
            workspace.revision,
            u64::try_from(row.get_i64("revision").unwrap()).unwrap()
        );
        let lease: ActiveOpLease =
            mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
                .unwrap();
        workspace.hydrate_operation_lease(Some(lease));
        workspace
    }

    pub(super) async fn peer(&self) -> Arc<MongoSandboxStore> {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
        let client = Client::with_uri_str(&uri).await.unwrap();
        Arc::new(
            MongoSandboxStore::open(&client, self.database.name())
                .await
                .unwrap(),
        )
    }

    pub(super) fn assert_runtime(&self, request: &InitializeWorkspaceRequest) {
        let binding = self.parent.runtime.as_ref().unwrap();
        let home_identity = self
            .parent
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap()
            .identity()
            .unwrap();
        let runtime = &request.provenance.as_ref().unwrap().runtime;
        assert_eq!(runtime.sandbox_id, self.parent.id.as_str());
        assert_eq!(runtime.generation, binding.provision_generation.unwrap());
        assert_eq!(runtime.boot_id, binding.boot_id.as_deref().unwrap());
        assert_eq!(runtime.home_identity, home_identity);
    }
}
