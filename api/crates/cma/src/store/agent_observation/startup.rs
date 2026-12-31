use super::*;
#[cfg(test)]
use crate::store::durability;

impl MongoAgentObservation {
    #[cfg(test)]
    pub(crate) async fn open(
        source: Arc<MongoSandboxStore>,
        coordinator: Arc<OwnershipCoordinator>,
    ) -> Result<Arc<Self>, AgentReadError> {
        let database = source.client.database(&source.agents.namespace().db);
        crate::store::schema::ensure_collections(&database, &[COLLECTION])
            .await
            .map_err(unavailable)?;
        Ok(Self::handles(source, coordinator))
    }

    pub(crate) async fn open_existing(
        source: Arc<MongoSandboxStore>,
        coordinator: Arc<OwnershipCoordinator>,
    ) -> Result<Arc<Self>, AgentReadError> {
        let database = source.client.database(&source.agents.namespace().db);
        let lookup = database
            .list_collection_names()
            .filter(doc! {"name":COLLECTION,"type":"collection"});
        let names = match tokio::time::timeout(Duration::from_secs(2), lookup).await {
            Ok(Ok(names)) => names,
            Ok(Err(error)) => {
                crate::startup::Dependency::observe_bounded_startup_io(&error, false);
                return Err(unavailable(error));
            }
            Err(error) => {
                crate::startup::Dependency::record_startup_io(true);
                return Err(unavailable(error));
            }
        };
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
        // The implicit unique _id index is the only access path. Epoch rows
        // retain their watermark; correctness never relies on TTL cleanup.
        #[cfg(test)]
        let database = source.client.database(&source.agents.namespace().db);
        Arc::new(Self {
            #[cfg(test)]
            leases: durability::majority_collection(&database, COLLECTION),
            #[cfg(test)]
            members: durability::majority_collection(&database, MEMBERS),
            source,
            coordinator,
        })
    }
}
