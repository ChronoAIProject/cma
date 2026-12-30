//! Provider snapshots and owner binding for the requestable NyxID catalog.

use std::collections::{BTreeMap, BTreeSet};

use crate::rules::nyxid_path_prefix;
use cma_types::ServiceId;
use layer2_core::sandbox::agent_access_catalog::{
    RequestableCatalog, RequestableService, MAX_CATALOG_ROWS,
};
use serde::Deserialize;

use super::{
    catalog::{require_unique_catalog_keys, CATALOG_PATH},
    protocol::{bounded_user_services, malformed, selected_catalog_service, valid_provider_id},
    requestable_rules::{
        nyxid_requestable_auth, nyxid_requestable_binding, nyxid_requestable_connection,
        nyxid_requestable_endpoint_allowed, nyxid_requestable_feed_complete,
        nyxid_requestable_feeds_bounded, nyxid_requestable_identity,
        nyxid_requestable_keys_present, nyxid_requestable_offering,
        nyxid_requestable_target_matches, NyxidRequestableAuth, NyxidRequestableBinding,
    },
    response::decode,
    NyxidTransport, ServiceConnectionError,
};

const OWNER_CATALOG_PATH: &str = "/api/v1/catalog";
#[derive(Deserialize)]
struct OwnerCatalog {
    entries: Vec<OwnerCatalogEntry>,
}

#[derive(Deserialize)]
struct OwnerCatalogEntry {
    slug: String,
    name: String,
    base_url: String,
    service_type: String,
    auth_method: String,
    inference: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
struct ServiceMetadata {
    services: Vec<ServiceIdentity>,
}

#[derive(Deserialize)]
struct ServiceIdentity {
    id: String,
    slug: String,
    base_url: String,
    service_type: String,
    visibility: String,
    is_active: bool,
    auth_method: String,
    service_category: String,
    identity_propagation_mode: String,
    identity_jwt_audience: Option<String>,
    forward_access_token: bool,
    inject_delegation_token: bool,
}

impl NyxidTransport<'_> {
    /// Read the complete requestable catalog for the already selected owner credential.
    // formal: blocked — Tokio join and reqwest owner-scoped reads | nyxid_requestable_feed_complete and nyxid_requestable_binding | requestable_snapshot_requires_all_owner_scoped_complete_feeds
    pub async fn requestable_catalog(
        &self,
        credential: &str,
    ) -> Result<RequestableCatalog, ServiceConnectionError> {
        let (catalog, metadata, user_services) = tokio::try_join!(
            async {
                let response = self
                    .send(
                        self.http
                            .get(self.endpoint(OWNER_CATALOG_PATH))
                            .query(&[("include_all", true)])
                            .bearer_auth(credential),
                        false,
                        None,
                    )
                    .await?;
                decode_complete::<OwnerCatalog>(response).await
            },
            async {
                let response = self
                    .send(
                        self.http
                            .get(self.endpoint(CATALOG_PATH))
                            .bearer_auth(credential),
                        false,
                        None,
                    )
                    .await?;
                decode_complete::<ServiceMetadata>(response).await
            },
            async {
                let response = self.user_services_response(credential, None).await?;
                bounded_user_services(decode_complete(response).await?)
            },
        )?;
        let catalog = join_catalog(catalog, metadata)?;
        let collisions: BTreeSet<_> = catalog
            .entries()
            .iter()
            .filter(|entry| {
                user_services.iter().any(|row| {
                    nyxid_requestable_binding(
                        &entry.slug,
                        &entry.catalog_id,
                        &row.id,
                        &row.slug,
                        row.catalog_service_id.as_deref(),
                    ) == NyxidRequestableBinding::Collision
                })
            })
            .map(|entry| entry.slug.clone())
            .collect();
        if !collisions.is_empty() {
            tracing::debug!(
                target: "cma::trigger::connections_nyxid::catalog::requestable",
                blocked_slugs = collisions.len(),
                "Catalog services have conflicting owner service bindings"
            );
        }
        let connections = catalog
            .entries()
            .iter()
            .filter_map(|entry| {
                let mut canonical = user_services.iter().filter(|row| {
                    nyxid_requestable_binding(
                        &entry.slug,
                        &entry.catalog_id,
                        &row.id,
                        &row.slug,
                        row.catalog_service_id.as_deref(),
                    ) == NyxidRequestableBinding::Canonical
                });
                let first = canonical.next().map(|row| row.id.as_str());
                let duplicate = canonical.next().is_some();
                let fallback = if first.is_none() {
                    selected_catalog_service(&entry.catalog_id, &user_services)
                        .map(|row| row.id.as_str())
                } else {
                    None
                };
                let id = nyxid_requestable_connection(first, duplicate, fallback)?;
                valid_provider_id(id).then(|| (entry.catalog_id.clone(), ServiceId::new(id)))
            })
            .collect();
        Ok(catalog.with_owner_connections(collisions, connections))
    }
}

// formal: blocked — reqwest status and headers plus Serde decoding | nyxid_requestable_feed_complete | incomplete_feeds_are_rejected
async fn decode_complete<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T, ServiceConnectionError> {
    if !nyxid_requestable_feed_complete(
        response.status().as_u16(),
        response
            .headers()
            .contains_key(reqwest::header::CONTENT_RANGE),
        response.headers().contains_key(reqwest::header::LINK),
    ) {
        return Err(malformed());
    }
    decode(response).await
}

// formal: blocked — BTreeMap indexing, Url origin and Serde fingerprint projection | nyxid_requestable_offering, nyxid_requestable_identity, nyxid_requestable_target_matches and nyxid_requestable_auth | requestable_catalog_pins_authority_and_approval_fingerprints
fn join_catalog(
    catalog: OwnerCatalog,
    metadata: ServiceMetadata,
) -> Result<RequestableCatalog, ServiceConnectionError> {
    #[derive(serde::Serialize)]
    #[serde(untagged)]
    enum ApprovalAuthMethod<'a> {
        Stored(&'a str),
        ProviderFallback((&'a str, &'a str)),
    }

    if !nyxid_requestable_feeds_bounded(
        catalog.entries.len(),
        metadata.services.len(),
        MAX_CATALOG_ROWS,
    ) {
        return Err(malformed());
    }
    require_catalog_identities(
        metadata
            .services
            .iter()
            .map(|row| row.id.as_str())
            .collect(),
    )?;
    require_catalog_identities(
        metadata
            .services
            .iter()
            .map(|row| row.slug.as_str())
            .collect(),
    )?;
    require_catalog_identities(
        catalog
            .entries
            .iter()
            .map(|row| row.slug.as_str())
            .collect(),
    )?;
    let slugs: BTreeMap<_, _> = metadata
        .services
        .iter()
        .map(|row| (row.slug.as_str(), row))
        .collect();
    let mut entries = Vec::new();
    let mut omitted_rows = 0;
    for row in catalog.entries {
        if !nyxid_requestable_offering(&row.service_type, row.inference.is_some()) {
            continue;
        }
        let identity = slugs.get(row.slug.as_str()).ok_or_else(malformed)?;
        if !nyxid_requestable_identity(
            identity.is_active,
            &identity.visibility,
            &identity.service_category,
            nyxid_path_prefix(row.slug.as_bytes(), b"platform-"),
        ) {
            continue;
        }
        let target = https_endpoint(&identity.base_url)?;
        if !nyxid_requestable_target_matches(
            &row.service_type,
            &identity.service_type,
            target.origin() == https_endpoint(&row.base_url)?.origin(),
        ) {
            return Err(malformed());
        }
        let stored = identity.auth_method.as_str();
        let resolved = row.auth_method.as_str();
        let auth_method = match nyxid_requestable_auth(stored, resolved) {
            NyxidRequestableAuth::Stored => ApprovalAuthMethod::Stored(stored),
            NyxidRequestableAuth::ProviderFallback => {
                ApprovalAuthMethod::ProviderFallback((stored, resolved))
            }
            NyxidRequestableAuth::Omit => {
                omitted_rows += 1;
                continue;
            }
        };
        entries.push(RequestableService {
            catalog_id: identity.id.clone(),
            slug: row.slug,
            name: row.name,
            approval_fingerprint: layer2_core::profiles::content_digest(&(
                target.as_str(),
                &identity.service_type,
                auth_method,
                &identity.identity_propagation_mode,
                &identity.identity_jwt_audience,
                identity.forward_access_token,
                identity.inject_delegation_token,
            ))
            .map_err(|_| malformed())?,
        });
    }
    if omitted_rows > 0 {
        tracing::warn!(
            target: "cma::trigger::connections_nyxid::catalog::requestable",
            omitted_rows,
            "Omitted requestable service catalog rows with unsupported authentication method combinations"
        );
    }
    RequestableCatalog::new(entries).map_err(|_| malformed())
}

// formal: blocked — Sorting borrowed Serde keys and mapping duplicate or empty keys to the wire refusal | nyxid_requestable_keys_present and nyxid_catalog_keys_unique | requestable_catalog_pins_authority_and_approval_fingerprints
fn require_catalog_identities(keys: Vec<&str>) -> Result<(), ServiceConnectionError> {
    if !nyxid_requestable_keys_present(&keys) {
        return Err(malformed());
    }
    require_unique_catalog_keys(keys)
}

// formal: blocked — Url::parse and component observations | nyxid_requestable_endpoint_allowed | requestable_catalog_pins_authority_and_approval_fingerprints
fn https_endpoint(value: &str) -> Result<reqwest::Url, ServiceConnectionError> {
    let url = reqwest::Url::parse(value).map_err(|_| malformed())?;
    if !nyxid_requestable_endpoint_allowed(
        url.scheme(),
        url.host().is_some(),
        url.username(),
        url.password().is_some(),
        url.query().is_some(),
        url.fragment().is_some(),
    ) {
        return Err(malformed());
    }
    Ok(url)
}
