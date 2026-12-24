//! Definitions that move to `cma-core-store`.

use super::*;

pub(crate) const COLLECTION: &str = "agent_access_requests";

pub(in crate::store) enum Error {
    Domain(AgentAccessError),
    Driver(mongodb::error::Error),
    Discovery(mongodb::error::Error),
    DiscoveryStopped,
}

impl From<AgentAccessError> for Error {
    fn from(value: AgentAccessError) -> Self {
        Self::Domain(value)
    }
}

impl From<mongodb::error::Error> for Error {
    fn from(value: mongodb::error::Error) -> Self {
        Self::Driver(value)
    }
}

pub(in super::super) async fn ensure_indexes(
    store: &MongoSandboxStore,
) -> Result<(), layer2_core::StoreError> {
    for keys in [
        doc! {"record.requester.agent_id":1,"record.created_at":-1},
        doc! {"record.requester.agent_id":1,"record.proposal.retry_of":1},
        doc! {"record.requester.sandbox_id":1,"record.phase":1},
        doc! {"record.phase":1,"record.retry_at":1,"record.lease.expires_at":1},
    ] {
        crate::store::schema::startup_indexes(
            &store.agent_access_requests,
            [mongodb::IndexModel::builder().keys(keys).build()],
        )
        .await
        .map_err(|_| {
            layer2_core::StoreError::Unavailable("Agent access request index unavailable".into())
        })?;
    }
    Ok(())
}
