use cma_types::{ServiceId, SubjectId};

use crate::rules::AccessRequestReadError;

/// Read the approved services for an exact owner and access request.
#[async_trait::async_trait]
pub trait ConnectionAccessRequestLookup: Send + Sync {
    async fn access_request_services(
        &self,
        owner: &SubjectId,
        id: &str,
    ) -> Result<Vec<ServiceId>, AccessRequestReadError>;
}
