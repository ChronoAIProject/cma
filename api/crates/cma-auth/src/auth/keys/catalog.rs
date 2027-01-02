use futures_util::StreamExt as _;

use layer2_core::ServiceId;

use super::{KeyIssuer, KeyIssuerError, ServiceListing, ServiceRow, SERVICES_PATH};
use crate::account_access_rules::service_connection::{
    select_service_connection, ConnectionCandidate, ConnectionSource,
};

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
    // formal: core — The issuer checks organization authority in its key scope plan. | account_access_rules::service_connection::select_service_connection
    pub(super) async fn resolve_service_rows<'a>(
        &self,
        owner_token: &str,
        rows: &'a [ServiceRow],
        wanted: &'a [ServiceId],
    ) -> Result<Vec<ServiceSelection<'a>>, KeyIssuerError> {
        self.selections(owner_token, rows, wanted, true).await
    }

    // formal: core — A consent link needs a usable listed connection, including organization permission. | account_access_rules::service_connection::select_service_connection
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

    // formal: core — Select a direct match before resolving a catalog alias. | account_access_rules::service_connection::select_service_connection
    async fn selections<'a>(
        &self,
        owner_token: &str,
        rows: &'a [ServiceRow],
        wanted: &'a [ServiceId],
        scope_plan: bool,
    ) -> Result<Vec<ServiceSelection<'a>>, KeyIssuerError> {
        let mut catalog = None;
        let mut resolved = Vec::with_capacity(wanted.len());
        for service in wanted {
            let slug = service.as_str();
            let (matching, candidates): (Vec<_>, Vec<_>) = rows
                .iter()
                .filter(|row| row.id == slug || row.slug.as_deref() == Some(slug))
                .map(|row| (row, candidate(row, slug)))
                .unzip();
            // An inactive direct match must never fall through to a catalog alias.
            let (row, route_slug) = if matching.is_empty()
                && rows.iter().any(|row| catalog_alias(row, slug))
            {
                let entries = match &catalog {
                    Some(entries) => entries,
                    None => catalog.insert(self.service_rows(SERVICES_PATH, owner_token).await?),
                };
                let row = resolve_alias(entries, rows, slug)
                    .filter(|row| {
                        select_service_connection(&[candidate(row, slug)], scope_plan).is_some()
                    })
                    .ok_or_else(|| KeyIssuerError::ServiceNotGranted(service.clone()))?;
                (row, Some(slug))
            } else {
                // NyxID's scope plan checks organization authority for the selected ID.
                let index = select_service_connection(&candidates, scope_plan)
                    .ok_or_else(|| KeyIssuerError::ServiceNotGranted(service.clone()))?;
                let row = matching[index];
                (row, row.slug.as_deref())
            };
            if !resolved
                .iter()
                .any(|selected: &ServiceSelection<'_>| selected.row.id == row.id)
            {
                resolved.push(ServiceSelection { row, route_slug });
            }
        }
        if resolved.is_empty() {
            return Err(KeyIssuerError::EmptyGrant);
        }
        Ok(resolved)
    }
}

fn catalog_alias(row: &ServiceRow, slug: &str) -> bool {
    row.catalog_service_id.is_some() && row.catalog_service_slug.as_deref() == Some(slug)
}

fn resolve_alias<'a>(
    catalog: &[ServiceRow],
    rows: &'a [ServiceRow],
    slug: &str,
) -> Option<&'a ServiceRow> {
    let mut identities = catalog
        .iter()
        .filter(|row| row.slug.as_deref() == Some(slug));
    let identity = identities.next()?;
    if identity.id.is_empty() || identity.is_active != Some(true) || identities.next().is_some() {
        return None;
    }
    let mut matching = rows.iter().filter(|row| {
        catalog_alias(row, slug) && row.catalog_service_id.as_deref() == Some(identity.id.as_str())
    });
    let row = matching.next()?;
    matching.next().is_none().then_some(row)
}

// formal: no decision — Translate a listed provider row into the shared selection inputs.
fn candidate(row: &ServiceRow, slug: &str) -> ConnectionCandidate {
    let source = &row.credential_source;
    let source = match source["type"].as_str() {
        Some("personal") => ConnectionSource::Personal,
        Some("org") => ConnectionSource::Organization {
            allowed: source["allowed"].as_bool().unwrap_or(false),
        },
        _ => ConnectionSource::Unspecified,
    };
    ConnectionCandidate {
        exact_id: row.id == slug,
        source,
        active: row.is_active == Some(true),
    }
}
