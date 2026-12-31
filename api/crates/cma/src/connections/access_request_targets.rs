use cma_connections::{AccessRequestReadError, ConnectionAccessRequestLookup};
use layer2_core::{sandbox::agent_access::AgentAccessError, ServiceId, SubjectId};

use crate::store::MongoSandboxStore;

#[async_trait::async_trait]
impl ConnectionAccessRequestLookup for MongoSandboxStore {
    // formal: blocked — The async Mongo store supplies the owner-scoped request and exact outcome. Connections access_request_read maps the returned observation to the browser response. | access_request_checks_capability_before_reading_and_keeps_service_order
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

// formal: no decision — Project the exact Layer 2 error tag into the connection read observation.
fn observe_store_error(error: AgentAccessError) -> AccessRequestReadError {
    match error {
        AgentAccessError::AccountDeletionInProgress => {
            AccessRequestReadError::AccountDeletionInProgress
        }
        AgentAccessError::NotFound => AccessRequestReadError::NotFound,
        AgentAccessError::Forbidden => AccessRequestReadError::Forbidden,
        AgentAccessError::OwnerAuthorityRequired => AccessRequestReadError::OwnerAuthorityRequired,
        AgentAccessError::ServiceConnectionRequired => {
            AccessRequestReadError::ServiceConnectionRequired
        }
        AgentAccessError::Invalid => AccessRequestReadError::Invalid,
        AgentAccessError::Conflict => AccessRequestReadError::Conflict,
        AgentAccessError::StaleGithubApproval => AccessRequestReadError::StaleGithubApproval,
        AgentAccessError::CatalogUnlisted => AccessRequestReadError::CatalogUnlisted,
        AgentAccessError::CatalogChanged => AccessRequestReadError::CatalogChanged,
        AgentAccessError::CatalogSlugCollision => AccessRequestReadError::CatalogSlugCollision,
        AgentAccessError::CatalogUnavailable => AccessRequestReadError::CatalogUnavailable,
        AgentAccessError::Unavailable => AccessRequestReadError::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::{observe_store_error, AccessRequestReadError as Read, AgentAccessError as Store};

    #[test]
    fn access_request_reader_projects_every_store_error() {
        for (observed, expected) in [
            (
                Store::AccountDeletionInProgress,
                Read::AccountDeletionInProgress,
            ),
            (Store::NotFound, Read::NotFound),
            (Store::Forbidden, Read::Forbidden),
            (Store::OwnerAuthorityRequired, Read::OwnerAuthorityRequired),
            (
                Store::ServiceConnectionRequired,
                Read::ServiceConnectionRequired,
            ),
            (Store::Invalid, Read::Invalid),
            (Store::Conflict, Read::Conflict),
            (Store::StaleGithubApproval, Read::StaleGithubApproval),
            (Store::CatalogUnlisted, Read::CatalogUnlisted),
            (Store::CatalogChanged, Read::CatalogChanged),
            (Store::CatalogSlugCollision, Read::CatalogSlugCollision),
            (Store::CatalogUnavailable, Read::CatalogUnavailable),
            (Store::Unavailable, Read::Unavailable),
        ] {
            assert_eq!(observe_store_error(observed), expected);
        }
    }
}
