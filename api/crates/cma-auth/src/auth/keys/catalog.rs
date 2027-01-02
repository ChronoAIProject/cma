use futures_util::StreamExt as _;

use layer2_core::ServiceId;

use super::{KeyIssuer, KeyIssuerError, ServiceListing, ServiceRow, SERVICES_PATH};
use crate::access_consent::{connection_plan, GrantStop, ListedService};

const MAX_BYTES: usize = 1024 * 1024;
const MAX_ROWS: usize = 1000;

pub(super) async fn rows(response: reqwest::Response) -> Result<Vec<ServiceRow>, KeyIssuerError> {
    let unavailable = |message: &str| KeyIssuerError::Unavailable(message.into());
    if response
        .content_length()
        .is_some_and(|length| length > MAX_BYTES as u64)
    {
        return Err(unavailable("service catalogue exceeds the byte limit"));
    }
    let mut body = Vec::new();
    let mut chunks = response.bytes_stream();
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk.map_err(|_| unavailable("service catalogue read failed"))?;
        if body.len().saturating_add(chunk.len()) > MAX_BYTES {
            return Err(unavailable("service catalogue exceeds the byte limit"));
        }
        body.extend_from_slice(&chunk);
    }
    let rows = serde_json::from_slice::<ServiceListing>(&body)
        .map_err(|_| unavailable("service catalogue is not valid JSON"))?
        .into_rows();
    if rows.len() > MAX_ROWS {
        return Err(unavailable("service catalogue exceeds the row limit"));
    }
    Ok(rows)
}

pub(super) struct ServiceSelection<'a> {
    pub(super) row: &'a ServiceRow,
    pub(super) route_slug: Option<&'a str>,
}

impl KeyIssuer {
    // formal: blocked — Resolve key services in order and request the catalog only for the first unresolved alias. | async, HTTP | Decided by access_consent::connection_plan and access_consent::connection_choice. | access_consent::io::consent_reads_follow_owner_and_provider_decisions
    pub(super) async fn resolve_service_rows<'a>(
        &self,
        owner_token: &str,
        rows: &'a [ServiceRow],
        wanted: &'a [ServiceId],
    ) -> Result<Vec<ServiceSelection<'a>>, KeyIssuerError> {
        self.selections(owner_token, rows, wanted, true).await
    }

    // formal: blocked — Read the owner connections before resolving aliases and stop on the first refusal. | async, HTTP | Decided by access_consent::connection_plan and access_consent::connection_choice. | access_consent::io::consent_reads_follow_owner_and_provider_decisions
    pub(in crate::auth) async fn consent_connections(
        &self,
        token: &str,
        wanted: &[ServiceId],
    ) -> Result<Vec<(String, Option<String>)>, KeyIssuerError> {
        let rows = self.service_rows(super::USER_SERVICES_PATH, token).await?;
        Ok(self
            .selections(token, &rows, wanted, false)
            .await?
            .into_iter()
            .map(|choice| (choice.row.id.clone(), choice.route_slug.map(str::to_owned)))
            .collect())
    }

    // formal: blocked — Read the catalog at most once and return the ordered selection or its first error. | async, HTTP | Decided by access_consent::connection_plan and access_consent::connection_choice. | access_consent::io::consent_reads_follow_owner_and_provider_decisions
    async fn selections<'a>(
        &self,
        owner_token: &str,
        rows: &'a [ServiceRow],
        wanted: &'a [ServiceId],
        scope_plan: bool,
    ) -> Result<Vec<ServiceSelection<'a>>, KeyIssuerError> {
        let unavailable = || KeyIssuerError::Unavailable("owner access changed".into());
        let listed: Vec<_> = rows.iter().map(listing).collect();
        let names: Vec<_> = wanted.iter().map(|service| service.as_str()).collect();
        let mut catalog: Option<Vec<ServiceRow>> = None;
        loop {
            let entries = catalog
                .as_deref()
                .map(|items: &[ServiceRow]| items.iter().map(listing).collect::<Vec<_>>());
            match connection_plan(&listed, &names, entries.as_deref(), scope_plan) {
                Err(GrantStop::ReadCatalog) => {
                    catalog = Some(self.service_rows(SERVICES_PATH, owner_token).await?);
                }
                Err(GrantStop::Refused(i)) => {
                    let service = wanted.get(i).ok_or_else(unavailable)?;
                    return Err(KeyIssuerError::ServiceNotGranted(service.clone()));
                }
                Err(GrantStop::Empty) => return Err(KeyIssuerError::EmptyGrant),
                Ok(routes) => {
                    return routes
                        .into_iter()
                        .map(|(index, route_slug)| {
                            let row = rows.get(index).ok_or_else(unavailable)?;
                            Ok(ServiceSelection { row, route_slug })
                        })
                        .collect();
                }
            }
        }
    }
}

// formal: no decision — Borrow the two optional source fields and the listed identity, aliases and activity without defaults.
fn listing(row: &ServiceRow) -> ListedService<'_> {
    ListedService {
        id: &row.id,
        slug: row.slug.as_deref(),
        catalog_id: row.catalog_service_id.as_deref(),
        catalog_slug: row.catalog_service_slug.as_deref(),
        source: row.credential_source["type"].as_str(),
        allowed: row.credential_source["allowed"].as_bool(),
        active: row.is_active,
    }
}

#[cfg(test)]
mod tests;
