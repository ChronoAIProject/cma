//! Owner-scoped read evidence, with the credential selected by the caller.

use cma_types::ServiceId;
use serde::Deserialize;
use tokio::time::Instant;

use super::inventory_rules::{
    github_catalog_index, github_default_evidence, github_detail_binding, github_evidence_state,
    github_exact_evidence, GitHubBindingDecision, GitHubEvidenceState,
};
use super::{NyxidTransport, ServiceConnectionError};
use crate::nyxid::{
    protocol::{malformed, matching_services, valid_provider_id, UserServiceRow},
    response::decode,
};

#[derive(Deserialize)]
struct Catalog {
    services: Vec<CatalogService>,
}

#[derive(Deserialize)]
struct CatalogService {
    id: String,
    slug: String,
}

#[derive(Deserialize)]
struct KeyDetail {
    id: String,
    slug: String,
    catalog_service_id: Option<String>,
    label: String,
    granted_scopes: Option<Vec<String>>,
    credential_type: Option<String>,
    is_active: Option<bool>,
    status: Option<String>,
    connection_status: Option<String>,
}

pub struct GitHubProviderDetail {
    pub id: String,
    pub label: String,
    pub granted_scopes: Option<Vec<String>>,
    pub state: GitHubEvidenceState,
}

pub enum GitHubDefaultBinding<'a> {
    Exact(&'a str),
    Missing,
    Unverified,
}

impl NyxidTransport<'_> {
    // formal: blocked — Read the catalog and owner-visible rows together, then identify the singleton service | reqwest and tokio::try_join! | inventory_rules::github_catalog_index and protocol::valid_provider_id establish the selected catalog identity | github_source_requires_a_single_catalog_slug
    pub async fn github_source(
        &self,
        credential: &str,
        service_slug: &str,
        deadline: Instant,
    ) -> Result<(String, Vec<UserServiceRow>), ServiceConnectionError> {
        let catalog = async {
            let response = self
                .send(
                    self.http
                        .get(self.endpoint("/api/v1/services"))
                        .bearer_auth(credential),
                    false,
                    Some(deadline),
                )
                .await?;
            decode::<Catalog>(response).await
        };
        let (mut catalog, rows) =
            tokio::try_join!(catalog, self.user_services(credential, Some(deadline)))?;
        let fields: Vec<_> = catalog
            .services
            .iter()
            .map(|row| row.slug.as_str())
            .collect();
        let index = github_catalog_index(service_slug, &fields).ok_or_else(malformed)?;
        let catalog_id = std::mem::take(&mut catalog.services[index].id);
        if !valid_provider_id(&catalog_id) {
            return Err(malformed());
        }
        Ok((catalog_id, rows))
    }

    // formal: blocked — Decode the exact provider row and validate its observed identity/status | reqwest and serde_json via response::decode | inventory_rules::github_detail_binding and inventory_rules::github_evidence_state establish the binding, scope and OAuth decisions | github_detail_read_checks_bound_identity_and_status
    pub async fn github_detail(
        &self,
        credential: &str,
        id: &str,
        slug: &str,
        catalog_id: &str,
        deadline: Instant,
    ) -> Result<GitHubProviderDetail, ServiceConnectionError> {
        let response = self
            .send(
                self.http
                    .get(self.endpoint(&format!("/api/v1/keys/{id}")))
                    .bearer_auth(credential),
                true,
                Some(deadline),
            )
            .await?;
        let detail: KeyDetail = decode(response).await?;
        let scopes = detail.granted_scopes.as_ref().map(|values| {
            let valid = values
                .iter()
                .take(101)
                .all(|scope| valid_provider_id(scope));
            (values.len(), valid)
        });
        if !github_detail_binding(
            (id, slug, catalog_id),
            (
                &detail.id,
                &detail.slug,
                detail.catalog_service_id.as_deref(),
            ),
            valid_provider_id(&detail.label),
            scopes,
        ) {
            return Err(malformed());
        }
        let state = github_evidence_state(
            detail.is_active,
            detail.credential_type.as_deref(),
            detail.status.as_deref(),
            detail.connection_status.as_deref(),
        );
        Ok(GitHubProviderDetail {
            id: detail.id,
            label: detail.label,
            granted_scopes: detail.granted_scopes,
            state,
        })
    }
}

pub fn github_default_binding<'a>(
    service_slug: &str,
    catalog_id: &str,
    rows: &'a [UserServiceRow],
) -> GitHubDefaultBinding<'a> {
    let matches = matching_services(&ServiceId::new(service_slug), rows);
    let first = matches.first().map(|row| {
        (
            row.is_allowed(),
            row.catalog_service_id.as_deref(),
            row.is_active,
        )
    });
    match github_default_evidence(catalog_id, matches.len(), first) {
        GitHubBindingDecision::Exact => matches
            .first()
            .copied()
            .map_or(GitHubDefaultBinding::Unverified, |row| {
                GitHubDefaultBinding::Exact(&row.id)
            }),
        GitHubBindingDecision::Missing => GitHubDefaultBinding::Missing,
        GitHubBindingDecision::Unverified => GitHubDefaultBinding::Unverified,
    }
}

pub fn github_exact_binding<'a>(
    connection_id: &str,
    catalog_id: &str,
    rows: &'a [UserServiceRow],
) -> Result<&'a UserServiceRow, ServiceConnectionError> {
    let ids: Vec<_> = rows.iter().map(|row| row.id.as_str()).collect();
    let index = github_catalog_index(connection_id, &ids).ok_or(ServiceConnectionError::Refused)?;
    let row = &rows[index];
    if !github_exact_evidence(
        catalog_id,
        row.catalog_service_id.as_deref(),
        row.is_usable(),
    ) {
        return Err(ServiceConnectionError::Refused);
    }
    Ok(row)
}
