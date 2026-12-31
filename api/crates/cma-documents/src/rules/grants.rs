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
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        use super::{no_share, remove_share_result};

        proof fn all_retained(rows: Seq<DocumentShare>, subject: &str)
            requires no_share(rows, subject, rows.len() as int)
            ensures rows.filter(|s: DocumentShare| s.subject@ != subject@) == rows
            decreases rows.len()
        {
            reveal(Seq::filter);
            if rows.len() > 0 {
                let prefix = rows.drop_last();
                assert(no_share(prefix, subject, prefix.len() as int));
                all_retained(prefix, subject);
                assert(prefix.push(rows.last()) =~= rows);
            }
        }

        assert forall |before: Seq<DocumentShare>, after: Seq<DocumentShare>, removed: bool|
            #[trigger] remove_share_result(before, after, subject, removed) implies
                retained_grants(before, after, subject)
                    && (!removed ==> after == before.filter(|s: DocumentShare| s.subject@ != subject@)) by {
            reveal_with_fuel(Seq::filter, 2);
            let keep = |s: DocumentShare| s.subject@ != subject@;
            if removed {
                let i = choose|i:int| 0 <= i < before.len() && #[trigger] before[i].subject@ == subject@ && no_share(before, subject, i)
                    && after == before.remove(i);
                let head = before.take(i);
                let rest = before.skip(i + 1);
                let item = seq![before[i]];
                assert(before =~= (head + item) + rest);
                assert(after =~= head + rest);
                Seq::filter_distributes_over_add(head, item, keep);
                Seq::filter_distributes_over_add(head + item, rest, keep);
                Seq::filter_distributes_over_add(head, rest, keep);
                assert(item.last() == before[i]);
                assert(item.drop_last() =~= Seq::empty());
                assert(!keep(item.last()));
                assert(item.filter(keep) =~= Seq::empty());
                assert((head + item).filter(keep) =~= head.filter(keep));
            } else {
                assert(before == after);
                assert(before.filter(keep) =~= before) by {
                    assert(forall|j:int| 0 <= j < before.len() ==> keep(#[trigger] before[j]));
                    all_retained(before, subject);
                }
            }
        }
    }
    let len = shares.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant shares.len() <= len, len == old(shares)@.len(),
        retained_grants(old(shares)@, shares@, subject),
        forall |before: Seq<DocumentShare>, after: Seq<DocumentShare>, removed: bool|
            #[trigger] super::remove_share_result(before, after, subject, removed) ==>
                retained_grants(before, after, subject)
                    && (!removed ==> after == before.filter(|s: DocumentShare| s.subject@ != subject@)),
        decreases shares.len()))]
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
