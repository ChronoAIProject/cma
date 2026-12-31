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

/// Check exact service text in the actual retained grant identities.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures profile_has_service_rule(grants@, service, found)))]
pub fn profile_has_service(grants: &[ServiceId], service: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= grants.len(),
            forall|prior: int| 0 <= prior < index ==> (#[trigger] grants@[prior]).0@ != service@,
        decreases grants.len() - index,
    ))]
    while index < grants.len() {
        if grants[index].as_str() == service {
            return true;
        }
        index += 1;
    }
    false
}

/// Append the original provider route after interpreting actual historic grants.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures profile_grant_model_requirement_added(
    old(services)@, access, provider, grants@, final(services)@
)))]
pub fn append_profile_grant_model_requirement(
    services: &mut Vec<ServiceId>,
    access: ModelAccess,
    provider: ModelConnectionServices,
    grants: &[ServiceId],
) {
    let model = match super::rules::model_connection(
        matches!(access, ModelAccess::OwnCredentials),
        profile_has_service(grants, provider.managed),
        profile_has_service(grants, provider.legacy_managed),
    ) {
        super::rules::ModelConnection::Subscription => provider.subscription,
        super::rules::ModelConnection::Managed => provider.managed,
        super::rules::ModelConnection::LegacyManaged => provider.legacy_managed,
    };
    services.push(ServiceId(model.to_owned()));
}

/// Keep the authorized profile scopes, then add each remaining grant once in grant order.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures profile_grant_integrations_rule(
    scopes@, grants@, provider, selected@
)))]
pub fn profile_grant_integrations(
    scopes: &[ServiceId],
    grants: &[ServiceId],
    provider: ModelConnectionServices,
) -> Vec<ServiceId> {
    let mut selected = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= scopes.len(),
            selected@.map_values(|service: ServiceId| service.0@)
                == scoped_grant_names(scopes@.take(index as int), grants@, provider),
        decreases scopes.len() - index,
    ))]
    while index < scopes.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost before = selected@; }
        let service = scopes[index].as_str();
        let include = !provider.contains(service) && profile_has_service(grants, service);
        if include {
            selected.push(ServiceId(service.to_owned()));
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let project = |row: ServiceId| row.0@;
            let included = |row: ServiceId| !provider_service(provider, row.0@)
                && service_in(grants@, row.0@);
            let prefix = scopes@.take(index as int);
            let row = scopes@[index as int];
            let next = scopes@.take(index as int + 1);
            assert(row.0@ == service@);
            assert(include == included(row));
            assert(next =~= prefix.push(row));
            prefix.lemma_filter_push(row, included);
            if include {
                assert(next.filter(included) =~= prefix.filter(included).push(row));
                assert(next.filter(included).map_values(project)
                    =~= prefix.filter(included).map_values(project).push(service@));
                assert(selected@.map_values(project) =~= before.map_values(project).push(service@));
            } else {
                assert(next.filter(included) =~= prefix.filter(included));
                assert(selected@ == before);
            }
        }
        index += 1;
    }

    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(scopes@.take(index as int) =~= scopes@); }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= grants.len(),
            selected@.map_values(|service: ServiceId| service.0@)
                == add_remaining_grants(scoped_grant_names(scopes@, grants@, provider),
                    grants@.take(index as int), provider),
        decreases grants.len() - index,
    ))]
    while index < grants.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost before = selected@; }
        let service = grants[index].as_str();
        let append = !provider.contains(service) && !profile_has_service(&selected, service);
        if append {
            selected.push(ServiceId(service.to_owned()));
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            proof fn service_projection_membership(services: Seq<ServiceId>, text: Seq<char>)
                ensures service_in(services, text) == services.map_values(|row: ServiceId| row.0@).contains(text)
            {
                let mapped = services.map_values(|row: ServiceId| row.0@);
                if service_in(services, text) {
                    let i = choose|i: int| 0 <= i < services.len() && (#[trigger] services[i]).0@ == text;
                    assert(mapped[i] == text);
                    mapped.lemma_index_contains(i);
                }
                if mapped.contains(text) {
                    let i = mapped.lemma_contains_to_index(text);
                    assert(services[i].0@ == text);
                }
            }
            let project = |row: ServiceId| row.0@;
            let initial = scoped_grant_names(scopes@, grants@, provider);
            let prefix = grants@.take(index as int);
            let next = grants@.take(index as int + 1);
            let row = grants@[index as int];
            assert(row.0@ == service@);
            assert(next =~= prefix.push(row));
            assert(next.drop_last() =~= prefix);
            assert(next.last() == row);
            service_projection_membership(before, service@);
            assert(append == (!provider_service(provider, service@)
                && !before.map_values(project).contains(service@)));
            reveal_with_fuel(add_remaining_grants, 2);
            if append {
                assert(add_remaining_grants(initial, next, provider)
                    =~= add_remaining_grants(initial, prefix, provider).push(service@));
                assert(selected@.map_values(project) =~= before.map_values(project).push(service@));
            } else {
                assert(add_remaining_grants(initial, next, provider)
                    == add_remaining_grants(initial, prefix, provider));
                assert(selected@ == before);
            }
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(grants@.take(index as int) =~= grants@); }
    selected
}

/// Collect the exact integration names before the existing sorted credential union.
#[cfg_attr(verus_keep_ghost, verus_spec(names => ensures profile_credential_candidates_rule(
    scopes@, baseline@, access, provider, names@
)))]
pub fn profile_credential_candidates<'a>(
    scopes: &'a [ServiceId],
    baseline: &'a [ServiceId],
    access: ModelAccess,
    provider: ModelConnectionServices,
) -> Vec<&'a str> {
    let mut names = Vec::new();
    append_profile_integration_names(&mut names, scopes, provider);
    append_profile_integration_names(&mut names, baseline, provider);
    if matches!(access, ModelAccess::ChronoaiManaged) {
        names.push(provider.managed);
    }
    names
}

/// Append the actual provider-filtered input without reordering it.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures profile_integration_names_appended(
    scopes@, provider, old(names)@, final(names)@
)))]
pub fn append_profile_integration_names<'a>(
    names: &mut Vec<&'a str>,
    scopes: &'a [ServiceId],
    provider: ModelConnectionServices,
) {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost prefix = names@; }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= scopes.len(),
            profile_integration_names_appended(scopes@.take(index as int), provider, prefix, names@),
        decreases scopes.len() - index,
    ))]
    while index < scopes.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {let ghost before = names@;}
        let service = scopes[index].as_str();
        let include = !provider.contains(service);
        if include {
            names.push(service);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let project = |id: &str| id@;
            let matches = |row: ServiceId| !provider_service(provider, row.0@);
            let prior = scopes@.take(index as int);
            let row = scopes@[index as int];
            let next = scopes@.take(index as int + 1);
            assert(row.0@ == service@);
            assert(include == matches(row));
            assert(next =~= prior.push(row));
            prior.lemma_filter_push(row, matches);
            if include {
                let labels = |row: ServiceId| row.0@;
                assert(next.filter(matches).map_values(labels)
                    =~= prior.filter(matches).map_values(labels).push(service@));
                assert(names@.map_values(project) =~= before.map_values(project).push(service@));
            } else {
                assert(next.filter(matches) == prior.filter(matches));
                assert(names@ == before);
            }
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(scopes@.take(index as int) =~= scopes@); }
}
