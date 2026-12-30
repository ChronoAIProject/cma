//! Bounded NyxID requirement evidence for one visitor's Trigger Launch.

use std::collections::BTreeMap;

use cma_types::ServiceId;
use futures_util::{future::BoxFuture, StreamExt as _};
use layer2_core::trigger_domain::{ServiceRequirement, ServiceRequirementState};
use tokio::time::{timeout_at, Instant};

use super::{
    protocol::{observed_requirement, selected_catalog_service, UserServiceRow},
    requirements_rules::{
        nyxid_requirements_catalog_needed, nyxid_requirements_probe, nyxid_requirements_route,
        NyxidRequirementBinding,
    },
    unavailable, NyxidTransport, ServiceConnectionError, PROVIDER_UNAVAILABLE,
};

impl NyxidTransport<'_> {
    /// Read provider evidence for the selected owner within the original deadline.
    // formal: blocked — Tokio deadline and awaited reqwest listing, catalog and key reads | nyxid_requirements_catalog_needed, nyxid_requirements_route and nyxid_requirements_probe | launch_requirements_use_catalog_only_for_missing_aliases; launch_requirements_probe_only_the_selected_usable_owner_row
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
        timeout_at(deadline, async move {
            let rows = self.user_services(credential, Some(deadline)).await?;
            let route_ids = if services.iter().any(|service| {
                let (state, _) = observed_requirement(service, &rows);
                nyxid_requirements_catalog_needed(
                    state == ServiceRequirementState::Missing,
                    rows.iter().any(|row| row.has_catalog_slug(service)),
                )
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
                    let (original, direct) = observed_requirement(service, &rows);
                    let route = nyxid_requirements_route(
                        original == ServiceRequirementState::Missing,
                        route_ids.get(service.as_str()).map(String::as_str),
                    );
                    let routed =
                        route.and_then(|catalog_id| selected_catalog_service(catalog_id, &rows));
                    let row = direct.or(routed);
                    let state = routed.map_or(original, UserServiceRow::requirement_state);
                    let binding = row.map(|row| NyxidRequirementBinding {
                        id: &row.id,
                        slug: &row.slug,
                        catalog_slug: row.catalog_service_slug.as_deref(),
                    });
                    if let Some(probe) = nyxid_requirements_probe(
                        service.as_str(),
                        state == ServiceRequirementState::Satisfied,
                        binding,
                    ) {
                        checks.push((index, probe));
                    }
                    ServiceRequirement {
                        service: service.clone(),
                        state,
                    }
                })
                .collect::<Vec<_>>();
            let mut probes: Vec<
                BoxFuture<'_, Result<(usize, ServiceRequirementState), ServiceConnectionError>>,
            > = Vec::with_capacity(checks.len());
            for (index, probe) in checks {
                probes.push(Box::pin(async move {
                    let state = self
                        .credential_requirement(
                            credential,
                            probe.id,
                            probe.slug,
                            probe.github,
                            Some(deadline),
                        )
                        .await?;
                    Ok::<_, ServiceConnectionError>((index, state))
                }));
            }
            let verified = futures_util::stream::iter(probes)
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
