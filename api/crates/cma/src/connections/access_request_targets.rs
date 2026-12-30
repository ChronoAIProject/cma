use cma_connections::{AccessRequestReadError, ConnectionAccessRequestLookup};
use layer2_core::{sandbox::agent_access::AgentAccessError, ServiceId, SubjectId};

use crate::store::MongoSandboxStore;

#[async_trait::async_trait]
impl ConnectionAccessRequestLookup for MongoSandboxStore {
    // formal: blocked — The async Mongo transaction supplies the owner-scoped request and its store outcome to the verified read result.
    async fn access_request_services(
        &self,
        owner: &SubjectId,
        id: &str,
    ) -> Result<Vec<ServiceId>, AccessRequestReadError> {
        self.access_request_connection_services(owner, id)
            .await
            .map_err(observe_store_error)
    }
}

// formal: blocked — Layer 2 AgentAccessError supplies the store vocabulary. The browser outcome is decided by the verified access_request_read rule.
fn observe_store_error(error: AgentAccessError) -> AccessRequestReadError {
    match error {
        AgentAccessError::NotFound => AccessRequestReadError::NotFound,
        AgentAccessError::Conflict => AccessRequestReadError::Conflict,
        AgentAccessError::Forbidden => AccessRequestReadError::Forbidden,
        AgentAccessError::AccountDeletionInProgress
        | AgentAccessError::OwnerAuthorityRequired
        | AgentAccessError::ServiceConnectionRequired
        | AgentAccessError::Invalid
        | AgentAccessError::StaleGithubApproval
        | AgentAccessError::CatalogUnlisted
        | AgentAccessError::CatalogChanged
        | AgentAccessError::CatalogSlugCollision
        | AgentAccessError::CatalogUnavailable
        | AgentAccessError::Unavailable => AccessRequestReadError::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::{observe_store_error, AccessRequestReadError as Read, AgentAccessError as Store};

    #[test]
    fn access_request_reader_classifies_every_store_error() {
        for (observed, expected) in [
            (Store::NotFound, Read::NotFound),
            (Store::Conflict, Read::Conflict),
            (Store::Forbidden, Read::Forbidden),
            (Store::AccountDeletionInProgress, Read::Unavailable),
            (Store::OwnerAuthorityRequired, Read::Unavailable),
            (Store::ServiceConnectionRequired, Read::Unavailable),
            (Store::Invalid, Read::Unavailable),
            (Store::StaleGithubApproval, Read::Unavailable),
            (Store::CatalogUnlisted, Read::Unavailable),
            (Store::CatalogChanged, Read::Unavailable),
            (Store::CatalogSlugCollision, Read::Unavailable),
            (Store::CatalogUnavailable, Read::Unavailable),
            (Store::Unavailable, Read::Unavailable),
        ] {
            assert_eq!(observe_store_error(observed), expected);
        }
    }
}
