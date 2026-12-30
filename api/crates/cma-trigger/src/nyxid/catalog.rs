use std::collections::BTreeMap;

use layer2_core::trigger_domain::{ServiceConnectionMetadata, ServiceConnectionMode};

use crate::rules::{
    nyxid_catalog_guidance, nyxid_catalog_keys_unique, nyxid_catalog_route, nyxid_catalog_text,
    nyxid_user_service_rows_allowed, NyxidCatalogSetup,
};
use cma_types::ServiceId;
use reqwest::{Response, Url};
use serde::Deserialize;
use tokio::time::Instant;

use super::{
    protocol::{bounded_user_services, malformed, selected_service, UserServiceRow},
    response::decode,
    transport::NyxidTransport,
    ServiceConnectionError,
};

pub const CATALOG_PATH: &str = "/api/v1/services";
const USER_SERVICES_PATH: &str = "/api/v1/user-services";

#[derive(Deserialize)]
struct Catalog {
    services: Vec<CatalogService>,
}

#[derive(Deserialize)]
struct CatalogService {
    slug: String,
    name: String,
    #[serde(default)]
    service_type: Option<String>,
    #[serde(default)]
    is_active: Option<bool>,
}

#[derive(Deserialize)]
struct RouteCatalog {
    services: Vec<RouteIdentity>,
}

#[derive(Deserialize)]
struct RouteIdentity {
    id: Option<String>,
    slug: String,
    is_active: Option<bool>,
}

impl NyxidTransport<'_> {
    pub async fn user_services(
        &self,
        credential: &str,
        deadline: Option<Instant>,
    ) -> Result<Vec<UserServiceRow>, ServiceConnectionError> {
        let response = self.user_services_response(credential, deadline).await?;
        bounded_user_services(decode(response).await?)
    }

    pub async fn user_services_response(
        &self,
        credential: &str,
        deadline: Option<Instant>,
    ) -> Result<Response, ServiceConnectionError> {
        self.send(
            self.http
                .get(self.endpoint(USER_SERVICES_PATH))
                .bearer_auth(credential),
            false,
            deadline,
        )
        .await
    }

    pub async fn catalog_route_ids(
        &self,
        credential: &str,
        deadline: Instant,
    ) -> Result<BTreeMap<String, String>, ServiceConnectionError> {
        let response = self
            .send(
                self.http
                    .get(self.endpoint(CATALOG_PATH))
                    .bearer_auth(credential),
                false,
                Some(deadline),
            )
            .await?;
        let catalog = decode::<RouteCatalog>(response).await?;
        if !nyxid_user_service_rows_allowed(catalog.services.len()) {
            return Err(malformed());
        }
        let routes: Vec<_> = catalog
            .services
            .into_iter()
            .filter_map(|row| {
                row.id
                    .filter(|id| nyxid_catalog_route(Some(id), row.is_active).is_some())
                    .map(|id| (row.slug, id))
            })
            .collect();
        require_unique_catalog_keys(routes.iter().map(|(slug, _)| slug.as_str()).collect())?;
        Ok(routes.into_iter().collect())
    }

    pub async fn catalog_metadata(
        &self,
        credential: &str,
        browser_origin: &Url,
        services: &[ServiceId],
    ) -> Result<Vec<ServiceConnectionMetadata>, ServiceConnectionError> {
        if services.is_empty() {
            return Ok(Vec::new());
        }
        // Both owner-bound reads use the same resolved credential. Neither
        // depends on the other's response; retain catalog-first decode errors
        // and validate both before projecting any connection metadata.
        let (catalog, connections) = tokio::join!(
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
                decode::<Catalog>(response).await
            },
            self.user_services(credential, None),
        );
        let catalog = catalog?;
        let connections = connections?;
        if !nyxid_user_service_rows_allowed(catalog.services.len()) {
            return Err(malformed());
        }
        for row in &catalog.services {
            if !valid_catalog_text(&row.slug, 128, true)
                || !valid_catalog_text(&row.name, 256, false)
            {
                return Err(malformed());
            }
        }
        require_unique_catalog_keys(
            catalog
                .services
                .iter()
                .map(|row| row.slug.as_str())
                .collect(),
        )?;
        let by_slug: BTreeMap<_, _> = catalog
            .services
            .iter()
            .map(|row| (row.slug.as_str(), row))
            .collect();
        let mut setup_url = browser_origin.clone();
        setup_url.set_path("/keys");
        services
            .iter()
            .map(|service| {
                let existing = selected_service(service, &connections);
                let slug = existing.map_or(service.as_str(), |connection| connection.slug.as_str());
                let row = by_slug.get(slug);
                let guidance = nyxid_catalog_guidance(
                    existing.map(|connection| connection.id.as_str()),
                    slug,
                    row.map(|row| row.name.as_str()),
                    row.and_then(|row| row.is_active),
                    row.and_then(|row| row.service_type.as_deref()),
                );
                let (connection_mode, setup_url) = match guidance.setup {
                    NyxidCatalogSetup::Repair(id) => {
                        let mut repair = setup_url.clone();
                        repair
                            .path_segments_mut()
                            .map_err(|_| malformed())?
                            .push(id);
                        (ServiceConnectionMode::Manual, Some(repair.to_string()))
                    }
                    NyxidCatalogSetup::Manual => {
                        (ServiceConnectionMode::Manual, Some(setup_url.to_string()))
                    }
                    NyxidCatalogSetup::Hosted => (ServiceConnectionMode::Hosted, None),
                    NyxidCatalogSetup::Unknown => (ServiceConnectionMode::Unknown, None),
                };
                Ok(ServiceConnectionMetadata {
                    service: service.clone(),
                    display_name: guidance.display.map(str::to_owned),
                    connection_mode,
                    setup_url,
                })
            })
            .collect()
    }
}

fn valid_catalog_text(value: &str, limit: usize, trimmed: bool) -> bool {
    let characters: Vec<_> = value.chars().take(limit + 1).collect();
    nyxid_catalog_text(&characters, value.len(), limit, trimmed)
}

pub(super) fn require_unique_catalog_keys(
    mut keys: Vec<&str>,
) -> Result<(), ServiceConnectionError> {
    keys.sort_unstable();
    if nyxid_catalog_keys_unique(&keys) {
        Ok(())
    } else {
        Err(malformed())
    }
}
