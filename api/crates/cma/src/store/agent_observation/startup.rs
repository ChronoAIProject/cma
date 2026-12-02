use super::*;

impl MongoAgentObservation {
    #[cfg(test)]
    pub(crate) async fn open(
        source: Arc<MongoSandboxStore>,
        coordinator: Arc<OwnershipCoordinator>,
    ) -> Result<Arc<Self>, AgentReadError> {
        let database = source.client.database(&source.agents.namespace().db);
        super::schema::ensure_collections(&database, &[COLLECTION])
            .await
            .map_err(unavailable)?;
        Ok(Self::handles(source, coordinator))
    }

    pub(crate) async fn open_existing(
        source: Arc<MongoSandboxStore>,
        coordinator: Arc<OwnershipCoordinator>,
    ) -> Result<Arc<Self>, AgentReadError> {
        let database = source.client.database(&source.agents.namespace().db);
        let names = database
            .list_collection_names()
            .filter(doc! {"name":COLLECTION,"type":"collection"})
            .await
            .map_err(unavailable)?;
        if names.is_empty() {
            return Err(AgentReadError::Unavailable(
                "Agent observation schema is missing".into(),
            ));
        }
        Ok(Self::handles(source, coordinator))
    }

    fn handles(
        source: Arc<MongoSandboxStore>,
        coordinator: Arc<OwnershipCoordinator>,
    ) -> Arc<Self> {
        let database = source.client.database(&source.agents.namespace().db);
        // The implicit unique _id index is the only access path. Epoch rows
        // retain their watermark; correctness never relies on TTL cleanup.
        Arc::new(Self {
            leases: super::durability::majority_collection(&database, COLLECTION),
            members: super::durability::majority_collection(
                &database,
                super::agent_ownership::MEMBERS,
            ),
            source,
            coordinator,
        })
    }
}
