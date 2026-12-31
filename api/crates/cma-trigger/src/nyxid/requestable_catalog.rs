//! Select the owner authority for the requestable NyxID catalog.

use std::future::Future;

use layer2_core::profiles::authoring::AuthoringCredential;
use layer2_core::sandbox::agent_access_catalog::RequestableCatalog;

use super::requestable_rules::{nyxid_requestable_credential, NyxidRequestableCredential};
use super::{NyxidTransport, ServiceConnectionError};

impl NyxidTransport<'_> {
    /// Prefer presented authority. Otherwise resolve the retained owner credential.
    // formal: blocked — Await the credential source before reqwest reads | blocked | nyxid_requestable_credential and requestable_catalog | owner_authority_selects_the_exact_catalog_credential
    pub async fn read_requestable_catalog<C>(
        &self,
        presented: Option<&AuthoringCredential>,
        lookup_owner_credential: impl Future<Output = Result<C, ServiceConnectionError>>,
        expose: fn(&C) -> &str,
    ) -> Result<RequestableCatalog, ServiceConnectionError> {
        let retained;
        let credential =
            match nyxid_requestable_credential(presented.map(AuthoringCredential::value)) {
                NyxidRequestableCredential::Presented { value } => value,
                NyxidRequestableCredential::LookupOwner => {
                    retained = lookup_owner_credential.await?;
                    expose(&retained)
                }
            };
        self.requestable_catalog(credential).await
    }
}
