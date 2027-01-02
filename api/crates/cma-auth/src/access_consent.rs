//! Selection of the provider connections required by a personal access grant.
#[cfg(verus_keep_ghost)]
use crate::account_access_rules::service_connection::service_connection_rule;
use crate::account_access_rules::service_connection::{
    select_service_connection, ConnectionCandidate, ConnectionSource,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("access_consent_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ListedService<'a> {
    pub id: &'a str,
    pub slug: Option<&'a str>,
    pub catalog_id: Option<&'a str>,
    pub catalog_slug: Option<&'a str>,
    pub source: Option<&'a str>,
    pub allowed: Option<bool>,
    pub active: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lookup<'a> {
    ReadCatalog,
    Refuse,
    Found {
        index: usize,
        id: &'a str,
        route_slug: Option<&'a str>,
    },
}

// Rule — A direct match precludes alias recovery even on refusal. An alias requires one live catalog identity and one authorized connection.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures connection_choice_rule(rows@, slug, catalog, for_key, result)
))]
pub fn connection_choice<'a>(
    rows: &[ListedService<'a>],
    slug: &'a str,
    catalog: Option<&[ListedService<'_>]>,
    for_key: bool,
) -> Lookup<'a> {
    let entries = catalog.unwrap_or(&[]);
    let mut matches = Vec::new();
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= entries.len(),
            matches@ == catalog_matches(entries@, slug, i as nat),
            forall |k: int| 0 <= k < matches.len() ==> #[trigger] matches@[k] < i,
        decreases entries.len() - i,
    ))]
    while i < entries.len() {
        if let Some(name) = entries[i].slug {
            if name == slug {
                matches.push(i);
            }
        }
        i += 1;
    }
    let mut identity = None;
    if matches.len() == 1 {
        let entry = entries[matches[0]];
        if !entry.id.is_empty() && entry.active == Some(true) {
            identity = Some(entry.id);
        }
    }

    #[cfg(verus_keep_ghost)]
    proof! { assert(identity == official_id(catalog, slug)); }
    let mut direct = Vec::new();
    let mut indices = Vec::new();
    let mut aliases = Vec::new();
    let mut evidence = false;
    let mut j = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant j <= rows.len(),
            (direct@, indices@, aliases@, evidence) == connections(rows@, slug, identity, j as nat),
            direct.len() == indices.len(),
            forall |k: int| 0 <= k < indices.len() ==> #[trigger] indices@[k] < j,
            forall |k: int| 0 <= k < aliases.len() ==> (#[trigger] aliases@[k]).0 < j,
        decreases rows.len() - j,
    ))]
    while j < rows.len() {
        let row = rows[j];
        let source = match row.source {
            Some(name) if name == "personal" => ConnectionSource::Personal,
            Some(name) if name == "org" => ConnectionSource::Organization {
                allowed: row.allowed == Some(true),
            },
            _ => ConnectionSource::Unspecified,
        };
        let candidate = ConnectionCandidate {
            exact_id: row.id == slug,
            active: row.active == Some(true),
            source,
        };
        if candidate.exact_id || matches!(row.slug, Some(name) if name == slug) {
            direct.push(candidate);
            indices.push(j);
        }
        if let (Some(name), Some(id)) = (row.catalog_slug, row.catalog_id) {
            if name == slug {
                evidence = true;
                if let Some(expected) = identity {
                    if id == expected {
                        aliases.push((j, candidate));
                    }
                }
            }
        }
        j += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        assert((direct@, indices@, aliases@, evidence) == connections(rows@, slug, official_id(catalog, slug), rows@.len()));
    }
    if !direct.is_empty() {
        let selected = select_service_connection(&direct, for_key);
        let result = match selected {
            Some(winner) => {
                let index = indices[winner];
                Lookup::Found {
                    index,
                    id: rows[index].id,
                    route_slug: rows[index].slug,
                }
            }
            None => Lookup::Refuse,
        };
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(direct_selection(rows@, direct@, indices@, for_key, selected, result)) by {
                reveal(direct_selection);
            }
            let (d, ix, _, _) = connections(rows@, slug, official_id(catalog, slug), rows@.len());
            assert(direct_selection(rows@, d, ix, for_key, selected, result));
            assert(connection_choice_rule(rows@, slug, catalog, for_key, result));
        }
        return result;
    }
    if !evidence {
        return Lookup::Refuse;
    }
    if catalog.is_none() {
        return Lookup::ReadCatalog;
    }
    if aliases.len() != 1 {
        return Lookup::Refuse;
    }
    let (index, candidate) = aliases[0];
    let single = [candidate];
    let chosen = select_service_connection(&single, for_key);
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(single@ =~= seq![candidate]);
        assert(service_connection_rule(seq![candidate], for_key, chosen));
        assert(chosen is None || chosen == Some(0usize));
    }
    if chosen.is_none() {
        return Lookup::Refuse;
    }
    Lookup::Found {
        index,
        id: rows[index].id,
        route_slug: Some(slug),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum GrantStop {
    Empty,
    ReadCatalog,
    Refused(usize),
}

// Rule — Stop at the first unresolved request. Otherwise retain the first route for each connection ID in request order and refuse an empty grant.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures connection_plan_rule(rows@, wanted@, catalog, for_key, result)
))]
pub fn connection_plan<'a>(
    rows: &[ListedService<'a>],
    wanted: &[&'a str],
    catalog: Option<&[ListedService<'_>]>,
    for_key: bool,
) -> Result<Vec<(usize, Option<&'a str>)>, GrantStop> {
    if wanted.is_empty() {
        return Err(GrantStop::Empty);
    }
    let mut routes = Vec::new();
    let mut ids: Vec<&str> = Vec::new();
    let mut i = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost mut choices = Seq::<Lookup>::empty(); }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= wanted.len(),
            choices.len() == i,
            forall |k: int| 0 <= k < i ==> (#[trigger] choices[k]) is Found
                && connection_choice_rule(rows@, wanted@[k], catalog, for_key, choices[k]),
            (routes@, ids@) == distinct_routes(choices),
        decreases wanted.len() - i,
    ))]
    while i < wanted.len() {
        let choice = connection_choice(rows, wanted[i], catalog, for_key);
        #[cfg(verus_keep_ghost)]
        proof! {
            let before = choices;
            choices = choices.push(choice);
            assert(choices.drop_last() =~= before);
            assert(choices[i as int] == choice);
        }
        match choice {
            Lookup::Refuse => {
                let stop = Err(GrantStop::Refused(i));
                #[cfg(verus_keep_ghost)]
                proof! {
                    assert(grant_trace(rows@, wanted@, catalog, for_key, choices, stop));
                    assert(connection_plan_rule(rows@, wanted@, catalog, for_key, stop));
                }
                return stop;
            }
            Lookup::ReadCatalog => {
                let stop = Err(GrantStop::ReadCatalog);
                #[cfg(verus_keep_ghost)]
                proof! {
                    assert(grant_trace(rows@, wanted@, catalog, for_key, choices, stop));
                    assert(connection_plan_rule(rows@, wanted@, catalog, for_key, stop));
                }
                return stop;
            }
            Lookup::Found {
                index,
                id,
                route_slug,
            } => {
                let duplicate = ids.iter().any(
                    #[cfg_attr(verus_keep_ghost, verus_spec(equal: bool => ensures equal == ((*prior)@ == id@)))]
                    |prior| *prior == id,
                );
                if !duplicate {
                    routes.push((index, route_slug));
                    ids.push(id);
                }
            }
        }
        i += 1;
    }
    let result = Ok(routes);
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(grant_trace(rows@, wanted@, catalog, for_key, choices, result));
        assert(connection_plan_rule(rows@, wanted@, catalog, for_key, result));
    }
    result
}
