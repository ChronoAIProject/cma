use std::collections::BTreeSet;

use layer2_core::profiles::authoring::AuthoringCredential;
use layer2_core::sandbox::agent_access_catalog::{
    RequestableCatalog, RequestableService, MAX_CATALOG_ROWS,
};

use super::super::{bounded_user_services, selected_catalog_service, valid_provider_id};
use super::*;

const OWNER_CATALOG_PATH: &str = "/api/v1/catalog";
const STORED_AUTH_METHODS: &[&str] = &[
    "bearer",
    "bot_bearer",
    "header",
    "query",
    "basic",
    "body",
    "token_exchange",
    "path",
    "aws_sigv4",
    "ifttt_webhook",
    "ifttt_mcp",
    "none",
];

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
                let response = self
                    .transport()
                    .user_services_response(credential, None)
                    .await?;
                bounded_user_services(decode_complete(response).await?)
            },
        )?;
        let catalog = join_catalog(catalog, metadata)?;
        let collisions: BTreeSet<_> = catalog
            .entries()
            .iter()
            .filter(|entry| {
                user_services.iter().any(|row| {
                    (row.slug == entry.slug || row.id == entry.slug)
                        && row.catalog_service_id.as_deref() != Some(entry.catalog_id.as_str())
                })
            })
            .map(|entry| entry.slug.clone())
            .collect();
        if !collisions.is_empty() {
            tracing::debug!(
                blocked_slugs = collisions.len(),
                "Catalog services have conflicting owner service bindings"
            );
        }
        let connections = catalog
            .entries()
            .iter()
            .filter_map(|entry| {
                let mut canonical = user_services.iter().filter(|row| {
                    row.slug == entry.slug
                        && row.catalog_service_id.as_deref() == Some(entry.catalog_id.as_str())
                });
                let row = match (canonical.next(), canonical.next()) {
                    (Some(row), None) => row,
                    (Some(_), Some(_)) => return None,
                    _ => selected_catalog_service(&entry.catalog_id, &user_services)?,
                };
                valid_provider_id(&row.id)
                    .then(|| (entry.catalog_id.clone(), ServiceId::new(&row.id)))
            })
            .collect();
        Ok(catalog.with_owner_connections(collisions, connections))
    }
}

async fn decode_complete<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T, ServiceConnectionError> {
    if response.status() != reqwest::StatusCode::OK
        || response
            .headers()
            .contains_key(reqwest::header::CONTENT_RANGE)
        || response.headers().contains_key(reqwest::header::LINK)
    {
        return Err(malformed());
    }
    decode(response).await
}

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

    if catalog.entries.len() > MAX_CATALOG_ROWS || metadata.services.len() > MAX_CATALOG_ROWS {
        return Err(malformed());
    }
    let mut slugs = BTreeMap::new();
    let mut ids = BTreeSet::new();
    for row in &metadata.services {
        if row.id.is_empty()
            || row.slug.is_empty()
            || !ids.insert(row.id.as_str())
            || slugs.insert(row.slug.as_str(), row).is_some()
        {
            return Err(malformed());
        }
    }
    let mut seen = BTreeSet::new();
    let mut entries = Vec::new();
    let mut omitted_rows = 0;
    for row in catalog.entries {
        if row.slug.is_empty() || !seen.insert(row.slug.clone()) {
            return Err(malformed());
        }
        if row.service_type != "http" || row.inference.is_some() {
            continue;
        }
        let identity = slugs.get(row.slug.as_str()).ok_or_else(malformed)?;
        if !identity.is_active
            || identity.visibility != "public"
            || !matches!(
                identity.service_category.as_str(),
                "connection" | "internal"
            )
            || (identity.service_category == "internal" && row.slug.starts_with("platform-"))
        {
            continue;
        }
        let target = https_endpoint(&identity.base_url)?;
        if identity.service_type != row.service_type
            || target.origin() != https_endpoint(&row.base_url)?.origin()
        {
            return Err(malformed());
        }
        let auth_method = match (identity.auth_method.as_str(), row.auth_method.as_str()) {
            (stored, resolved) if stored == resolved && STORED_AUTH_METHODS.contains(&stored) => {
                ApprovalAuthMethod::Stored(stored)
            }
            (stored @ "none", resolved @ ("bearer" | "header" | "query" | "path")) => {
                ApprovalAuthMethod::ProviderFallback((stored, resolved))
            }
            _ => {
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
            omitted_rows,
            "Omitted requestable service catalog rows with unsupported authentication method combinations"
        );
    }
    RequestableCatalog::new(entries).map_err(|_| malformed())
}

fn https_endpoint(value: &str) -> Result<reqwest::Url, ServiceConnectionError> {
    let url = reqwest::Url::parse(value).map_err(|_| malformed())?;
    if url.scheme() != "https"
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(malformed());
    }
    Ok(url)
}

#[cfg(test)]
mod tests;
