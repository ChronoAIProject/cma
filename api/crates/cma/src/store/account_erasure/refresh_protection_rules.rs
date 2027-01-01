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
