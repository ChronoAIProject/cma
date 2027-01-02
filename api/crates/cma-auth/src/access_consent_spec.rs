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
    let evidence = exists |i: int| 0 <= i < n
        && is_name((#[trigger] rows[i]).catalog_slug, slug) && rows[i].catalog_id is Some;
    if n == 0 {
        (seq![], seq![], seq![], evidence)
    } else {
        let k = (n - 1) as int;
        let (direct, indices, aliases, _) = connections(rows, slug, identity, k as nat);
        let row = rows[k];
        let exact = row.id@ == slug@;
        let matched = exact || is_name(row.slug, slug);
        let source = if is_name(row.source, "personal") { ConnectionSource::Personal }
            else if is_name(row.source, "org") {
                ConnectionSource::Organization { allowed: row.allowed is Some && row.allowed->Some_0 }
            } else { ConnectionSource::Unspecified };
        let candidate = ConnectionCandidate { exact_id: exact, active: row.active is Some && row.active->Some_0, source };
        let alias = is_name(row.catalog_slug, slug) && row.catalog_id is Some;
        let official = alias && is_name(identity, row.catalog_id.unwrap());
        (if matched { direct.push(candidate) } else { direct },
         if matched { indices.push(k as usize) } else { indices },
         if official { aliases.push((k as usize, candidate)) } else { aliases },
         evidence)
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
        if entry.id@.len() > 0 && entry.active is Some && entry.active->Some_0 { Some(entry.id) } else { None }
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
        Err(stop) => {
            ||| stop matches GrantStop::Refused(i) && i + 1 == choices.len() && choices.last() is Refuse
            ||| stop is ReadCatalog && choices.last() is ReadCatalog
        },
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


pub open spec fn gap_names<'a>(
    live: bool, all: Option<bool>, allowed: Option<&[String]>,
    required: Seq<(String, Option<String>)>, n: nat,
) -> Option<Seq<&'a String>>
    decreases n,
{
    if n == 0 { Some(seq![]) }
    else if !live || all is None || allowed is None { None }
    else {
        let i = (n - 1) as int;
        let before = gap_names(live, all, allowed, required, i as nat);
        let (id, slug) = required[i];
        if all.unwrap() || service_is_covered(id, allowed.unwrap()@) { before }
        else if before is None || slug is None { None }
        else { Some(before.unwrap().push(&slug.unwrap())) }
    }
}

proof fn unreadable_scope(
    live: bool, all: Option<bool>, allowed: Option<&[String]>,
    required: Seq<(String, Option<String>)>, n: nat,
)
    requires n <= required.len(), gap_names(live, all, allowed, required, n) is None,
    ensures gap_names(live, all, allowed, required, required.len()) is None,
    decreases required.len() - n,
{
    if n < required.len() {
        assert(gap_names(live, all, allowed, required, n + 1) is None);
        unreadable_scope(live, all, allowed, required, n + 1);
    }
}

pub open spec fn missing_names_rule(
    live: bool, all: Option<bool>, allowed: Option<&[String]>,
    required: Seq<(String, Option<String>)>, result: Option<Vec<&String>>,
) -> bool {
    let names = gap_names(live, all, allowed, required, required.len());
    match result {
        Some(found) => names == Some(found@),
        None => names is None,
    }
}

pub open spec fn review_services_rule(point: ReviewPoint<'_>, result: ReviewAction) -> bool {
    match point {
        ReviewPoint::Start { offered, provider } => {
            &&& result is ReadOwner <==> offered && provider
            &&& result is Skip <==> !offered || !provider
        },
        ReviewPoint::Owner { owner, subject, valid } => {
            let exact = subject is Some && subject.unwrap()@ == owner@;
            &&& result is CheckCredential <==> exact && valid
            &&& result is Unavailable <==> !exact || !valid
        },
        ReviewPoint::Requirements { key, handle, empty } => {
            &&& result is Skip <==> !key && (!handle || empty)
            &&& result is ReadToken <==> key || (handle && !empty)
        },
        ReviewPoint::Credential { handle, empty, live, selected } => {
            let usable = selected is None || (live && selected is Some && selected->Some_0);
            let needs = handle && !empty;
            &&& result is Skip <==> usable && !needs
            &&& result is ReadConnections <==> usable && needs && live
            &&& result is Unavailable <==> !usable || (needs && !live)
        },
        ReviewPoint::Connections { key, read } => {
            let resolved = read is Granted;
            let failed = read is Failure;
            &&& result is Compare <==> resolved
            &&& result is Propagate <==> key && !resolved
            &&& result is Unavailable <==> !key && failed
            &&& result is Skip <==> !key && !failed && !resolved
        },
        ReviewPoint::Scope { key, renewed, missing } => {
            let may_renew = !key && !renewed;
            let covered = missing is Some && !missing->Some_0;
            &&& result is Skip <==> covered
            &&& result is Renew <==> may_renew && !covered
            &&& result is Name <==> !may_renew && missing is Some && missing->Some_0
            &&& result is Unavailable <==> !may_renew && missing is None
        },
        ReviewPoint::Renewed { offered, success, same, handle } => {
            &&& result is Skip <==> !offered
            &&& result is Compare <==> offered && success && same && handle
            &&& result is Unavailable <==> offered && (!success || !same || !handle)
        },
    }
}

}
