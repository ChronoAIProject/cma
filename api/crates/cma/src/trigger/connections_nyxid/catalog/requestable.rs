use layer2_core::profiles::authoring::AuthoringCredential;
use layer2_core::sandbox::agent_access_catalog::RequestableCatalog;

use super::{NyxidServiceConnectionBroker, ServiceConnectionError, SubjectId};

impl NyxidServiceConnectionBroker {
    pub(in crate::trigger::connections_nyxid) async fn read_requestable_catalog(
        &self,
        owner: &SubjectId,
        presented: Option<&AuthoringCredential>,
    ) -> Result<RequestableCatalog, ServiceConnectionError> {
        let retained;
        let credential = match presented {
            Some(credential) => credential.value(),
            None => {
                retained = self.credential(owner).await?;
                retained.expose()
            }
        };
        self.transport().requestable_catalog(credential).await
    }
}

#[cfg(test)]
mod tests;
