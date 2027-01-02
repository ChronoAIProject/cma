use cma::store::account_erasure::refresh_protection_rules::{
    new_refresh_protection, record_refresh_protection, refresh_revalidation_roots,
    refresh_root_names, RefreshHold,
};
use vstd::prelude::*;

verus! {

fn refresh_starts_without_new_protections() {
    let fold = new_refresh_protection();
    assert(fold.observations().len() == 0 && fold.protected_ids() =~= Set::<Seq<char>>::empty() && fold.protected_roots() =~= Set::<Seq<char>>::empty() && fold.organization_roots() =~= Set::<Seq<char>>::empty()); // checks erasure_refresh_protection_start_rule with refresh_starts_without_new_protections in store::account_erasure::context::refresh_starts_without_new_protections
}

fn refresh_keeps_protections_from_all_sources_and_preserves_their_kind() {
    let mut fold = new_refresh_protection();
    record_refresh_protection(&mut fold, RefreshHold::Resource { id: "live-agent", cache_root: false });
    record_refresh_protection(&mut fold, RefreshHold::Resource { id: "sidecar-root", cache_root: true });
    record_refresh_protection(&mut fold, RefreshHold::OrganizationSandbox("policy-root"));
    record_refresh_protection(&mut fold, RefreshHold::Resource { id: "last-foreign", cache_root: true });
    let ghost ids = fold.protected_ids() =~= set!["live-agent"@, "sidecar-root"@, "policy-root"@, "last-foreign"@];
    let ghost roots = fold.protected_roots() =~= set!["sidecar-root"@, "policy-root"@, "last-foreign"@];
    let ghost organizations = fold.organization_roots() =~= set!["policy-root"@];
    assert(fold.observations().len() == 4 && ids && roots && organizations); // checks erasure_refresh_protection_fold_rule with refresh_keeps_protections_from_all_sources_and_preserves_their_kind in store::account_erasure::context::refresh_protection_uses_new_roots_and_flushes_on_early_return
}

fn revalidation_includes_inventory_cached_and_new_only_roots() {
    let mut fold = new_refresh_protection();
    let no_input: &[&String] = &[];
    proof! {
        let sequence = no_input@.map_values(|id: &String| id@);
        assert(sequence =~= Seq::<Seq<char>>::empty());
        sequence.to_set_ensures();
        assert(refresh_root_names(no_input@) =~= Set::<Seq<char>>::empty());
        assert(fold.protected_roots() =~= Set::<Seq<char>>::empty());
    }
    let empty = refresh_revalidation_roots(no_input, no_input, &fold);
    let ghost empty_names = refresh_root_names(empty@);
    record_refresh_protection(&mut fold, RefreshHold::Resource { id: "sidecar-only", cache_root: true });
    record_refresh_protection(&mut fold, RefreshHold::Resource { id: "agent", cache_root: false });
    assert(fold.protected_roots() =~= set!["sidecar-only"@]);
    let sole = refresh_revalidation_roots(no_input, no_input, &fold);
    let ghost sole_names = refresh_root_names(sole@);
    record_refresh_protection(&mut fold, RefreshHold::OrganizationSandbox("overlap"));
    let overlap = "overlap".to_owned();
    let inventory_only = "inventory-only".to_owned();
    let cached_only = "cached-only".to_owned();
    let inventory: &[&String] = &[&overlap, &inventory_only];
    let cached: &[&String] = &[&cached_only, &overlap];
    let all = refresh_revalidation_roots(inventory, cached, &fold);
    proof! {
        let inventoried = inventory@.map_values(|id: &String| id@);
        let previously_protected = cached@.map_values(|id: &String| id@);
        assert(fold.protected_roots() =~= set!["sidecar-only"@, "overlap"@]);
        assert(inventoried =~= seq!["overlap"@, "inventory-only"@]);
        assert(previously_protected =~= seq!["cached-only"@, "overlap"@]);
        inventoried.to_set_ensures();
        previously_protected.to_set_ensures();
        assert(inventoried.to_set() =~= set!["overlap"@, "inventory-only"@]);
        assert(previously_protected.to_set() =~= set!["cached-only"@, "overlap"@]);
    }
    assert(empty_names =~= Set::<Seq<char>>::empty() && sole_names =~= set!["sidecar-only"@] && refresh_root_names(all@) =~= set!["inventory-only"@, "cached-only"@, "sidecar-only"@, "overlap"@]); // checks erasure_refresh_revalidation_rule with revalidation_includes_inventory_cached_and_new_only_roots in store::account_erasure::context::refresh_revalidation_keeps_all_root_sources_in_order
}

}
