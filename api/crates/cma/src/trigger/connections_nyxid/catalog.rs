#[cfg(test)]
use super::ServiceId;
use layer2_core::profiles::authoring::AuthoringCredential;
use layer2_core::sandbox::agent_access_catalog::RequestableCatalog;

use super::{NyxidServiceConnectionBroker, SecretValue, ServiceConnectionError, SubjectId};

impl NyxidServiceConnectionBroker {
    // formal: no decision — Forward the presented authority and deferred owner lookup to Trigger
    pub(in crate::trigger::connections_nyxid) async fn read_requestable_catalog(
        &self,
        owner: &SubjectId,
        presented: Option<&AuthoringCredential>,
    ) -> Result<RequestableCatalog, ServiceConnectionError> {
        self.transport()
            .read_requestable_catalog(presented, self.credential(owner), SecretValue::expose)
            .await
    }
}

#[cfg(test)]
mod requestable {
    use super::*;
    mod tests;
}

#[cfg(test)]
#[path = "catalog_tests.rs"]
mod tests;
