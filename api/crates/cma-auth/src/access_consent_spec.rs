verus! {

pub open spec fn is_name(name: Option<&str>, slug: &str) -> bool {
    name is Some && name.unwrap()@ == slug@
}

pub open spec fn catalog_matches(entries: Seq<ListedService>, slug: &str, n: nat) -> Seq<usize>
    decreases n,
{
    if n == 0 { seq![] } else {
        let k = (n - 1) as int;
        let earlier = catalog_matches(entries, slug, k as nat);
        if is_name(entries[k].slug, slug) { earlier.push(k as usize) } else { earlier }
    }
}

pub open spec fn connections<'a>(
    rows: Seq<ListedService<'a>>, slug: &str, identity: Option<&str>, n: nat,
) -> (Seq<ConnectionCandidate>, Seq<usize>, Seq<(usize, ConnectionCandidate)>, bool)
    decreases n,
{
    if n == 0 {
        (seq![], seq![], seq![], false)
    } else {
        let k = (n - 1) as int;
        let (direct, indices, aliases, evidence) = connections(rows, slug, identity, k as nat);
        let row = rows[k];
        let exact = row.id@ == slug@;
        let matched = exact || is_name(row.slug, slug);
        let source = if is_name(row.source, "personal") { ConnectionSource::Personal }
            else if is_name(row.source, "org") {
                ConnectionSource::Organization { allowed: row.allowed == Some(true) }
            } else { ConnectionSource::Unspecified };
        let candidate = ConnectionCandidate { exact_id: exact, active: row.active == Some(true), source };
        let alias = is_name(row.catalog_slug, slug) && row.catalog_id is Some;
        let official = alias && is_name(identity, row.catalog_id.unwrap());
        (if matched { direct.push(candidate) } else { direct },
         if matched { indices.push(k as usize) } else { indices },
         if official { aliases.push((k as usize, candidate)) } else { aliases },
         evidence || alias)
    }
}

#[verifier::opaque]
pub open spec fn direct_selection(
    rows: Seq<ListedService>, direct: Seq<ConnectionCandidate>, indices: Seq<usize>, for_key: bool,
    winner: Option<usize>, result: Lookup,
) -> bool {
    &&& service_connection_rule(direct, for_key, winner)
    &&& match winner {
        None => result is Refuse,
        Some(i) => {
            let index = indices[i as int];
            result == Lookup::Found { index, id: rows[index as int].id, route_slug: rows[index as int].slug }
        },
    }
}

pub open spec fn official_id<'a>(catalog: Option<&[ListedService<'a>]>, slug: &str) -> Option<&'a str> {
    let entries = if catalog is Some { catalog.unwrap()@ } else { seq![] };
    let matches = catalog_matches(entries, slug, entries.len());
    if matches.len() == 1 {
        let entry = entries[matches[0] as int];
        if entry.id@.len() > 0 && entry.active == Some(true) { Some(entry.id) } else { None }
    } else { None }
}

pub open spec fn connection_choice_rule(
    rows: Seq<ListedService>, slug: &str, catalog: Option<&[ListedService]>, for_key: bool, result: Lookup,
) -> bool {
    let identity = official_id(catalog, slug);
    let (direct, indices, aliases, evidence) = connections(rows, slug, identity, rows.len());
    if direct.len() > 0 {
        exists |winner: Option<usize>| #[trigger] direct_selection(rows, direct, indices, for_key, winner, result)
    } else if evidence && catalog is None {
        result is ReadCatalog
    } else if !evidence || aliases.len() != 1 {
        result is Refuse
    } else {
        let (index, candidate) = aliases[0];
        let winner = if result is Refuse { None } else { Some(0usize) };
        &&& service_connection_rule(seq![candidate], for_key, winner)
        &&& result is Refuse || result == Lookup::Found { index, id: rows[index as int].id, route_slug: Some(slug) }
    }
}

pub open spec fn distinct_routes<'a>(choices: Seq<Lookup<'a>>)
    -> (Seq<(usize, Option<&'a str>)>, Seq<&'a str>)
    decreases choices.len(),
{
    if choices.len() == 0 { (seq![], seq![]) } else {
        let (routes, ids) = distinct_routes(choices.drop_last());
        match choices.last() {
            Lookup::Found { index, id, route_slug } =>
                if exists |p: int| 0 <= p < ids.len() && (#[trigger] ids[p])@ == id@ {
                    (routes, ids)
                } else {
                    (routes.push((index, route_slug)), ids.push(id))
                },
            _ => (routes, ids),
        }
    }
}

pub open spec fn grant_trace(
    rows: Seq<ListedService>, wanted: Seq<&str>, catalog: Option<&[ListedService]>, for_key: bool,
    choices: Seq<Lookup>, result: Result<Vec<(usize, Option<&str>)>, GrantStop>,
) -> bool {
    &&& 0 < choices.len() <= wanted.len()
    &&& forall |i: int| 0 <= i < choices.len() ==>
        connection_choice_rule(rows, wanted[i], catalog, for_key, #[trigger] choices[i])
        && (i + 1 < choices.len() ==> choices[i] is Found)
    &&& match result {
        Err(GrantStop::Empty) => false,
        Err(GrantStop::Refused(i)) => i + 1 == choices.len() && choices.last() is Refuse,
        Err(GrantStop::ReadCatalog) => choices.last() is ReadCatalog,
        Ok(routes) => {
            &&& choices.len() == wanted.len() && choices.last() is Found
            &&& routes@ == distinct_routes(choices).0
        },
    }
}

pub open spec fn connection_plan_rule(
    rows: Seq<ListedService>, wanted: Seq<&str>, catalog: Option<&[ListedService]>, for_key: bool,
    result: Result<Vec<(usize, Option<&str>)>, GrantStop>,
) -> bool {
    if wanted.len() == 0 {
        result == Err::<Vec<(usize, Option<&str>)>, GrantStop>(GrantStop::Empty)
    } else {
        exists |choices: Seq<Lookup>| #[trigger] grant_trace(rows, wanted, catalog, for_key, choices, result)
    }
}

}
