//! The service list, selected connection and consent IDs of the same key.
use layer2_core::sandbox::{InitialServiceConnection, Sandbox, ServiceConnectionSelection};
use layer2_core::ServiceId;
use std::collections::BTreeSet;

pub(crate) struct CredentialKeyScope<'a> {
    pub(crate) services: Vec<ServiceId>,
    pub(crate) connection: Option<ServiceConnectionSelection>,
    pub(crate) repository: Option<&'a InitialServiceConnection>,
    pub(crate) consent: BTreeSet<ServiceId>,
}

// formal: blocked — Collect consent IDs as a set and sort and deduplicate only the unrevised service union. | cross-crate call | cma-auth proves consent_targets::key_scope. CMA passes the revision including an absent connection, the initial pair, reaches and every grant. | store::sandbox_mongo_integration_tests::released_runtime_revival_tests::revive_successor_tests::cleared_connection_uses_only_revised_services_for_consent_and_mint
pub(crate) fn credential_key_scope(sandbox: &Sandbox) -> CredentialKeyScope<'_> {
    let state = &sandbox.credential;
    let initial = state.source.initial_connection();
    let revision = state.service_scope.as_ref().map(|scope| {
        let services = scope
            .services
            .iter()
            .map(ServiceId::as_str)
            .collect::<Vec<_>>();
        let connection = scope
            .connection
            .as_ref()
            .map(|row| (row.service.as_str(), row.connection_id.as_str()));
        (services, connection)
    });
    let own = state
        .reaches
        .iter()
        .map(ServiceId::as_str)
        .collect::<Vec<_>>();
    let grants = state
        .service_grants
        .iter()
        .flat_map(|grant| &grant.services)
        .map(ServiceId::as_str)
        .collect::<Vec<_>>();
    let scope = cma_auth::consent_targets::key_scope(
        revision
            .as_ref()
            .map(|(names, pair)| (names.as_slice(), *pair)),
        initial.map(|row| {
            (
                row.selection.service.as_str(),
                row.selection.connection_id.as_str(),
            )
        }),
        &own,
        &grants,
    );
    let services = scope.services.into_iter().map(ServiceId::new);
    CredentialKeyScope {
        services: if scope.revised {
            services.collect()
        } else {
            services.collect::<BTreeSet<_>>().into_iter().collect()
        },
        connection: scope
            .connection
            .map(|(service, id)| ServiceConnectionSelection {
                service: ServiceId::new(service),
                connection_id: id.to_owned(),
            }),
        repository: initial.filter(|_| scope.retains_initial),
        consent: scope.consent.into_iter().map(ServiceId::new).collect(),
    }
}
