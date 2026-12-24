//! Definitions that move to `cma-core-store`.

use super::*;

pub(crate) fn issuance_connection_ref(
    sandbox: &Sandbox,
    issuance: &crate::sandbox::CredentialIssuance,
) -> Option<String> {
    let selected = sandbox.credential.selected_connection()?;
    let original = issuance.owner_authority?;
    let generation_floor = sandbox.credential.service_access_generation_floor();
    (issuance.generation > generation_floor
        && original.scope == retirement_scope(&retirement_services(sandbox)))
    .then(|| selected.connection_id.clone())
}

pub(super) fn retirement_services(sandbox: &Sandbox) -> BTreeSet<ServiceId> {
    let selected = sandbox.credential.selected_connection();
    sandbox
        .credential
        .effective_reaches()
        .into_iter()
        .map(|service| {
            selected
                .filter(|connection| connection.service == service)
                .map_or(service, |connection| {
                    ServiceId::new(connection.connection_id.clone())
                })
        })
        .collect()
}

pub(super) fn retirement_scope(required: &BTreeSet<ServiceId>) -> [u8; 32] {
    let mut digest = Sha256::new();
    digest.update(b"cma-retirement-service-scope-v1");
    for service in required {
        let value = service.as_str().as_bytes();
        digest.update((value.len() as u64).to_be_bytes());
        digest.update(value);
    }
    digest.finalize().into()
}
