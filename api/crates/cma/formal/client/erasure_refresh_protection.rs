use cma::store::account_erasure::refresh_protection_rules::{
    new_refresh_protection, record_refresh_protection, RefreshHold,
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

}
