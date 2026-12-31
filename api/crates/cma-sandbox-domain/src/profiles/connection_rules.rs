use super::sandbox::ModelAccess;
use cma_sandbox_contract::agent_provider::ModelConnectionServices;
use cma_types::ServiceId;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("connection_rules_spec.rs");

/// Select the original integration services in order, excluding the three provider IDs.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures integration_service_projection(scopes, provider, selected@)))]
pub fn integration_service_names<'a>(
    scopes: &'a [ServiceId],
    provider: ModelConnectionServices,
) -> Vec<&'a ServiceId> {
    let mut selected = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= scopes.len(),
            selected@.map_values(|id: &ServiceId| *id)
                == scopes@.take(index as int).filter(|row: ServiceId| !provider_service(provider, row.0@)),
        decreases scopes.len() - index,
    ))]
    while index < scopes.len() {
        let service = &scopes[index];
        if !provider.contains(service.as_str()) {
            selected.push(service);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let before = scopes@.take(index as int);
            let row = scopes@[index as int];
            before.lemma_filter_push(row, |item: ServiceId| !provider_service(provider, item.0@));
            assert(scopes@.take(index as int + 1) =~= before.push(row));
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(scopes@.take(index as int) =~= scopes@); }
    selected
}

/// Keep every integration requirement and append the selected provider once.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures profile_model_requirement_added(
    old(services)@, access, provider, final(services)@
)))]
pub fn append_profile_model_requirement(
    services: &mut Vec<ServiceId>,
    access: ModelAccess,
    provider: ModelConnectionServices,
) {
    let service = match access {
        ModelAccess::ChronoaiManaged => provider.managed,
        ModelAccess::OwnCredentials => provider.subscription,
    };
    services.push(ServiceId(service.to_owned()));
}
