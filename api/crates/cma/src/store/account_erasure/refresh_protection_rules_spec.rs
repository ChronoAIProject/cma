verus! {

pub open spec fn refresh_hold_fields(hold: RefreshHold<'_>) -> (Seq<char>, bool, bool) {
    match hold {
        RefreshHold::Resource { id, cache_root } => (id@, cache_root, false),
        RefreshHold::OrganizationSandbox(id) => (id@, true, true),
    }
}

pub open spec fn refresh_protection_sets(
    observed: Seq<(Seq<char>, bool, bool)>,
) -> (Set<Seq<char>>, Set<Seq<char>>, Set<Seq<char>>)
    decreases observed.len(),
{
    if observed.len() == 0 {
        (Set::empty(), Set::empty(), Set::empty())
    } else {
        let (protected, roots, organizations) = refresh_protection_sets(observed.drop_last());
        let (id, cache_root, organization) = observed.last();
        (
            protected.insert(id),
            if cache_root { roots.insert(id) } else { roots },
            if organization { organizations.insert(id) } else { organizations },
        )
    }
}

pub open spec fn refresh_protection_valid(fold: RefreshProtectionFold) -> bool {
    &&& vstd::laws_eq::obeys_deep_eq::<String>()
    &&& fold.sets_valid()
    &&& refresh_protection_sets(fold.observations())
        == (fold.protected_ids(), fold.protected_roots(), fold.organization_roots())
}

pub open spec fn erasure_refresh_protection_start_rule(fold: RefreshProtectionFold) -> bool {
    &&& refresh_protection_valid(fold)
    &&& fold.observations().len() == 0
    &&& fold.protected_ids() =~= Set::<Seq<char>>::empty()
    &&& fold.protected_roots() =~= Set::<Seq<char>>::empty()
    &&& fold.organization_roots() =~= Set::<Seq<char>>::empty()
}

pub open spec fn erasure_refresh_protection_fold_rule(
    before: RefreshProtectionFold, hold: RefreshHold<'_>, after: RefreshProtectionFold,
) -> bool {
    let (id, cache_root, organization) = refresh_hold_fields(hold);
    &&& refresh_protection_valid(after)
    &&& after.observations() == before.observations().push((id, cache_root, organization))
    &&& after.protected_ids() == before.protected_ids().insert(id)
    &&& after.protected_roots() == if cache_root { before.protected_roots().insert(id) } else { before.protected_roots() }
    &&& after.organization_roots() == if organization { before.organization_roots().insert(id) } else { before.organization_roots() }
}

pub open spec fn refresh_root_names(ids: Seq<&String>) -> Set<Seq<char>> {
    ids.map_values(|id: &String| id@).to_set()
}

pub open spec fn erasure_refresh_revalidation_rule(
    inventory: Seq<&String>, cached: Seq<&String>, fold: RefreshProtectionFold, roots: Seq<&String>,
) -> bool {
    refresh_root_names(roots) =~= refresh_root_names(inventory)
        .union(refresh_root_names(cached))
        .union(fold.protected_roots())
}

}
