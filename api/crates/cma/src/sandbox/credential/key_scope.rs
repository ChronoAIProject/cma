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

// formal: blocked — Observe binding ID syntax and optional endpoint text separately. | cross-crate call | cma-auth proves retirement_custody::material_authority. CMA passes the source, provider ID bytes, state version and expiry. | sandbox::credential::tests::legacy_admission_tests::material_checks_use_the_route_or_the_source_specific_digest
pub(crate) fn material_authority(
    source: &layer2_core::sandbox::SandboxCredentialSource,
    authority: &layer2_core::sandbox::SandboxCredentialAuthority,
) -> Option<cma_auth::retirement_custody::MaterialKind> {
    use cma_auth::retirement_custody::MaterialSource;
    use layer2_core::sandbox::SandboxCredentialSource as Source;
    let observed = match source {
        Source::Managed => MaterialSource::Managed,
        Source::ManagedConnection { .. } => MaterialSource::ManagedConnection,
        Source::Binding {
            binding_id,
            tool_endpoint,
        } => {
            let valid_id = (1..=128).contains(&binding_id.len())
                && binding_id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
            let endpoint = tool_endpoint.as_deref().filter(|_| valid_id).map(|value| {
                !value.is_empty()
                    && value.len() <= 4096
                    && !value.chars().any(char::is_whitespace)
                    && !value.chars().any(char::is_control)
            });
            MaterialSource::Binding { valid_id, endpoint }
        }
        Source::Provided { key_sha256 } => MaterialSource::Provided(key_sha256.as_bytes()),
    };
    cma_auth::retirement_custody::material_authority(
        observed,
        authority.provider_key_id.as_bytes(),
        authority.provider_state_version,
        &authority.expires_at,
    )
}
