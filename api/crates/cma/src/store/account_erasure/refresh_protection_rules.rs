//! The protection sets gathered by one account inventory refresh.

use std::collections::HashSet;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("refresh_protection_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RefreshHold<'a> {
    Resource { id: &'a str, cache_root: bool },
    OrganizationSandbox(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RefreshProtectionFold {
    pub protected: HashSet<String>,
    pub roots: HashSet<String>,
    pub organizations: HashSet<String>,
    #[cfg(verus_keep_ghost)]
    observed: Ghost<Seq<(Seq<char>, bool, bool)>>,
}

#[cfg(verus_keep_ghost)]
verus! {
impl RefreshProtectionFold {
    pub closed spec fn observations(self) -> Seq<(Seq<char>, bool, bool)> {
        self.observed@
    }

    pub closed spec fn protected_ids(self) -> Set<Seq<char>> {
        self.protected.deep_view()
    }

    pub closed spec fn protected_roots(self) -> Set<Seq<char>> {
        self.roots.deep_view()
    }

    pub closed spec fn organization_roots(self) -> Set<Seq<char>> {
        self.organizations.deep_view()
    }

    pub closed spec fn sets_valid(self) -> bool {
        &&& vstd::std_specs::hash::hash_set_inv(&self.protected)
        &&& vstd::std_specs::hash::hash_set_inv(&self.roots)
        &&& vstd::std_specs::hash::hash_set_inv(&self.organizations)
    }
}

proof fn refresh_root_names_join(before: Seq<&String>, after: Seq<&String>)
    ensures refresh_root_names(before + after)
        =~= refresh_root_names(before).union(refresh_root_names(after)),
{
    let left = before.map_values(|id: &String| id@);
    let right = after.map_values(|id: &String| id@);
    let both = (before + after).map_values(|id: &String| id@);
    assert(both =~= left + right);
    left.to_set_ensures();
    right.to_set_ensures();
    both.to_set_ensures();
    assert forall |id: Seq<char>| #[trigger] both.to_set().contains(id)
        <==> left.to_set().contains(id) || right.to_set().contains(id) by {
        if both.contains(id) {
            let i = choose |i: int| 0 <= i < both.len() && both[i] == id;
            if i < left.len() {
                assert(left[i] == id);
                assert(left.contains(id));
            } else {
                assert(right[i - left.len()] == id);
                assert(right.contains(id));
            }
        }
        if left.contains(id) {
            let i = choose |i: int| 0 <= i < left.len() && left[i] == id;
            assert(both[i] == id);
            assert(both.contains(id));
        }
        if right.contains(id) {
            let i = choose |i: int| 0 <= i < right.len() && right[i] == id;
            assert(both[left.len() + i] == id);
            assert(both.contains(id));
        }
    }
}
}

/// Include the inventoried, cached and newly observed Sandbox roots in the query.
#[cfg_attr(verus_keep_ghost, verus_spec(roots =>
    requires refresh_protection_valid(*fold),
    ensures erasure_refresh_revalidation_rule(inventory@, cached@, *fold, roots@),
))]
pub fn refresh_revalidation_roots<'a>(
    inventory: &[&'a String],
    cached: &[&'a String],
    fold: &'a RefreshProtectionFold,
) -> Vec<&'a String> {
    let mut roots = Vec::new();
    let mut phase: usize = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant phase <= 2,
            roots@ == if phase == 0 { Seq::empty() } else if phase == 1 { inventory@ } else { inventory@ + cached@ },
        decreases 2 - phase,
    ))]
    while phase < 2 {
        let observed = if phase == 0 { inventory } else { cached };
        #[cfg(verus_keep_ghost)]
        proof_decl! { let ghost previous = roots@; }
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant index <= observed.len(), phase < 2,
                observed == if phase == 0 { inventory } else { cached },
                previous == if phase == 0 { Seq::empty() } else { inventory@ },
                roots@ == previous + observed@.take(index as int),
            decreases observed.len() - index,
        ))]
        while index < observed.len() {
            roots.push(observed[index]);
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(observed@.take(index + 1).drop_last() =~= observed@.take(index as int));
            }
            index += 1;
        }
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(observed@.take(observed.len() as int) =~= observed@);
        }
        phase += 1;
    }

    #[cfg(verus_keep_ghost)]
    proof! {
        reveal(RefreshProtectionFold::sets_valid);
        broadcast use vstd::std_specs::hash::group_hash_axioms;
        assert(vstd::std_specs::hash::obeys_key_model::<String>());
    }
    let iter = fold.roots.iter();
    #[cfg(verus_keep_ghost)]
    proof_decl! {
        let ghost fresh = vstd::std_specs::iter::IteratorSpec::remaining(&iter);
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(cursor =>
        invariant roots@ + vstd::std_specs::iter::IteratorSpec::remaining(&cursor.iter)
            == inventory@ + cached@ + fresh,
        ensures roots@ == inventory@ + cached@ + fresh,
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&cursor.iter).len()
    ))]
    for id in iter {
        roots.push(id);
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        reveal(RefreshProtectionFold::protected_roots);
        let names = |id: String| id@;
        assert(fresh.unref().to_set() == fold.roots@);
        assert(fresh.map_values(|id: &String| id@) =~= fresh.unref().map_values(names));
        fresh.unref().lemma_to_set_map_commutes(names);
        assert(refresh_root_names(fresh) =~= fold.protected_roots());
        refresh_root_names_join(inventory@, cached@);
        refresh_root_names_join(inventory@ + cached@, fresh);
    }
    roots
}

#[cfg_attr(verus_keep_ghost, verus_spec(fold =>
    ensures erasure_refresh_protection_start_rule(fold),
))]
pub fn new_refresh_protection() -> RefreshProtectionFold {
    let fold = RefreshProtectionFold {
        protected: HashSet::new(),
        roots: HashSet::new(),
        organizations: HashSet::new(),
        #[cfg(verus_keep_ghost)]
        observed: verus_exec_expr!(Ghost(Seq::empty())),
    };
    #[cfg(verus_keep_ghost)]
    proof! {
        reveal(vstd::laws_eq::obeys_deep_eq);
        broadcast use vstd::laws_eq::group_laws_eq;
        assert(vstd::laws_eq::obeys_deep_eq::<String>());
        reveal(RefreshProtectionFold::sets_valid);
        reveal(RefreshProtectionFold::observations);
        reveal(RefreshProtectionFold::protected_ids);
        reveal(RefreshProtectionFold::protected_roots);
        reveal(RefreshProtectionFold::organization_roots);
        assert(fold.protected_ids() =~= Set::<Seq<char>>::empty());
        assert(fold.protected_roots() =~= Set::<Seq<char>>::empty());
        assert(fold.organization_roots() =~= Set::<Seq<char>>::empty());
    }
    fold
}

/// Record the protection supplied by one observed row or lineage ID.
#[cfg_attr(verus_keep_ghost, verus_spec(
    requires refresh_protection_valid(*old(fold)),
    ensures erasure_refresh_protection_fold_rule(*old(fold), hold, *final(fold)),
))]
pub fn record_refresh_protection(fold: &mut RefreshProtectionFold, hold: RefreshHold<'_>) {
    let (id, cache_root, organization) = match hold {
        RefreshHold::Resource { id, cache_root } => (id, cache_root, false),
        RefreshHold::OrganizationSandbox(id) => (id, true, true),
    };
    #[cfg(verus_keep_ghost)]
    proof_decl! {
        let ghost next = fold.observations().push((id@, cache_root, organization));
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(refresh_hold_fields(hold) == (id@, cache_root, organization));
        assert(next.drop_last() =~= fold.observations());
        assert(next.last() == refresh_hold_fields(hold));
        reveal(RefreshProtectionFold::sets_valid);
        reveal(RefreshProtectionFold::protected_ids);
        reveal(RefreshProtectionFold::protected_roots);
        reveal(RefreshProtectionFold::organization_roots);
    }

    let protected_id = id.to_owned();
    #[cfg(verus_keep_ghost)]
    proof_decl! {
        let ghost before = fold.protected;
        let ghost incoming = protected_id;
    }
    let _inserted = fold.protected.insert(protected_id);
    #[cfg(verus_keep_ghost)]
    proof! {
        vstd::std_specs::hash::lemma_hash_set_insert_ensures_if_obeys_deep_eq(
            &before, &fold.protected, incoming, _inserted,
        );
    }

    if cache_root {
        let root_id = id.to_owned();
        #[cfg(verus_keep_ghost)]
        proof_decl! {
            let ghost before = fold.roots;
            let ghost incoming = root_id;
        }
        let _inserted = fold.roots.insert(root_id);
        #[cfg(verus_keep_ghost)]
        proof! {
            vstd::std_specs::hash::lemma_hash_set_insert_ensures_if_obeys_deep_eq(
                &before, &fold.roots, incoming, _inserted,
            );
        }
    }

    if organization {
        let organization_id = id.to_owned();
        #[cfg(verus_keep_ghost)]
        proof_decl! {
            let ghost before = fold.organizations;
            let ghost incoming = organization_id;
        }
        let _inserted = fold.organizations.insert(organization_id);
        #[cfg(verus_keep_ghost)]
        proof! {
            vstd::std_specs::hash::lemma_hash_set_insert_ensures_if_obeys_deep_eq(
                &before, &fold.organizations, incoming, _inserted,
            );
        }
    }

    #[cfg(verus_keep_ghost)]
    {
        fold.observed = verus_exec_expr!(Ghost(next));
    }
}
