//! Bounded NyxID requirement evidence for one visitor's Trigger Launch.

use std::collections::BTreeMap;

use cma_types::ServiceId;
use futures_util::StreamExt as _;
use layer2_core::trigger_domain::{ServiceRequirement, ServiceRequirementState};
use tokio::time::{timeout_at, Instant};

use super::{
    protocol::{requirement_state, selected_catalog_service, selected_service, UserServiceRow},
    unavailable, NyxidTransport, ServiceConnectionError, PROVIDER_UNAVAILABLE,
};

impl NyxidTransport<'_> {
    /// Read provider evidence for the selected owner within the original deadline.
    pub async fn requirements(
        &self,
        credential: &str,
        services: &[ServiceId],
        deadline: Instant,
    ) -> Result<Vec<ServiceRequirement>, ServiceConnectionError> {
        if services.is_empty() {
            return Ok(Vec::new());
        }
        if Instant::now() >= deadline {
            return Err(unavailable(PROVIDER_UNAVAILABLE));
        }
        // The listing, parallel detail and readiness checks, and their bodies
        // all share the remaining time.
        timeout_at(deadline, async {
            let rows = self.user_services(credential, Some(deadline)).await?;
            let route_ids = if services.iter().any(|service| {
                requirement_state(service, &rows) == ServiceRequirementState::Missing
                    && rows.iter().any(|row| row.has_catalog_slug(service))
            }) {
                self.catalog_route_ids(credential, deadline).await?
            } else {
                BTreeMap::new()
            };
            let mut checks = Vec::new();
            let mut requirements = services
                .iter()
                .enumerate()
                .map(|(index, service)| {
                    let original = requirement_state(service, &rows);
                    let row = if original == ServiceRequirementState::Missing {
                        route_ids
                            .get(service.as_str())
                            .and_then(|catalog_id| selected_catalog_service(catalog_id, &rows))
                    } else {
                        selected_service(service, &rows)
                    };
                    let state = row.map_or(original, UserServiceRow::requirement_state);
                    if let Some(row) = row.filter(|_| state == ServiceRequirementState::Satisfied) {
                        let github = row.slug == "api-github"
                            || service.as_str() == "api-github"
                            || row.catalog_service_slug.as_deref() == Some("api-github");
                        checks.push((index, row.id.clone(), row.slug.clone(), github));
                    }
                    ServiceRequirement {
                        service: service.clone(),
                        state,
                    }
                })
                .collect::<Vec<_>>();
            let verified = futures_util::stream::iter(checks)
                .map(|(index, id, slug, github)| async move {
                    Ok::<_, ServiceConnectionError>((
                        index,
                        self.credential_requirement(credential, &id, &slug, github, Some(deadline))
                            .await?,
                    ))
                })
                .buffer_unordered(4)
                .collect::<Vec<_>>()
                .await;
            for result in verified {
                let (index, state) = result?;
                requirements[index].state = state;
            }
            Ok(requirements)
        })
        .await
        .map_err(|_| unavailable(PROVIDER_UNAVAILABLE))?
    }
}
