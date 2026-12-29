use super::{
    grant_view, remove_share, revocation, DocumentError, DocumentShare, DocumentShareView,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("grants_spec.rs");

/// Rule — Remove every matching grant and keep all other entries in their original order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revoke_grants_result(old(shares)@, final(shares)@, subject, result)))]
pub fn revoke_grants(shares: &mut Vec<DocumentShare>, subject: &str) -> Result<(), DocumentError> {
    let len = shares.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant shares.len() <= len, len == old(shares)@.len(),
        retained_grants(old(shares)@, shares@, subject), decreases shares.len()))]
    while remove_share(shares, subject) {}
    revocation(shares.len() != len)
}

/// Rule — Every original grant contributes one view in grant order, even when its name is absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_views_result(observed@, result@)))]
pub fn grant_views(observed: Vec<(DocumentShare, Option<String>)>) -> Vec<DocumentShareView> {
    let mut views = Vec::with_capacity(observed.len());
    #[cfg_attr(verus_keep_ghost, verus_spec(iter =>
        invariant iter.seq() == observed@, views.len() as int == iter.index(), grant_view_prefix(observed@, views@),
        ensures iter.seq() == observed@, views.len() as int == iter.index(), grant_view_prefix(observed@, views@),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&iter.iter).len()
    ))]
    for (grant, name) in observed {
        views.push(grant_view(grant, name));
    }
    views
}
