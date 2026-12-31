use super::{comment_removal, revocation, DocumentComment, DocumentError, StoredLink};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retention_spec.rs");

/// Rule — Remove all matching link IDs in place, keeping the complete ordered remainder.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revoke_links_result(old(rows)@, final(rows)@, id, result)))]
pub fn revoke_links(rows: &mut Vec<StoredLink>, id: &str) -> Result<(), DocumentError> {
    let before = rows.len();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(), rows.len() <= old(rows)@.len(),
            link_prefix(rows@, id, index as int),
            link_retained(old(rows)@, rows@, id),
        decreases rows.len() - index
    ))]
    while index < rows.len() {
        if rows[index].metadata.id.as_str() == id {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                use super::retained_links;

                let rows = rows@;
                let at = index as int;
                assert(retained_links(rows.remove(at), id) == retained_links(rows, id)) by {
                    reveal_with_fuel(Seq::filter, 2);
                    let keep = |row: StoredLink| row.metadata.id@ != id@;
                    let head = rows.take(at);
                    let item = seq![rows[at]];
                    let rest = rows.skip(at + 1);
                    assert(rows =~= (head + item) + rest);
                    assert(rows.remove(at) =~= head + rest);
                    Seq::filter_distributes_over_add(head, item, keep);
                    Seq::filter_distributes_over_add(head + item, rest, keep);
                    Seq::filter_distributes_over_add(head, rest, keep);
                    assert(item.last() == rows[at]);
                    assert(item.drop_last() =~= Seq::empty());
                    assert(!keep(item.last()));
                    assert(item.filter(keep) =~= Seq::empty());
                    assert((head + item).filter(keep) =~= head.filter(keep));
                }
            }
            rows.remove(index);
        } else {
            index += 1;
        }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        use super::retained_links;

        proof fn unchanged_link(rows: Seq<StoredLink>, id: &str)
            requires link_prefix(rows, id, rows.len() as int),
            ensures retained_links(rows, id) == rows,
            decreases rows.len(),
        {
            reveal(Seq::filter);
            if rows.len() > 0 {
                let prefix = rows.drop_last();
                assert(link_prefix(prefix, id, prefix.len() as int));
                unchanged_link(prefix, id);
                assert(prefix.push(rows.last()) =~= rows);
            }
        }

        unchanged_link(rows@, id);
    }
    revocation(rows.len() != before)
}

/// Rule — Authorize the first matching comment before removing every matching ID.
/// Keep the ordered remainder and leave the input unchanged on refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures erase_comments_result(old(rows)@, final(rows)@, id, owner, caller, result)))]
pub fn erase_comments(
    rows: &mut Vec<DocumentComment>,
    id: &str,
    owner: &str,
    caller: &str,
) -> Result<(), DocumentError> {
    comment_removal(rows, id, owner, caller)?;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(), rows.len() <= old(rows)@.len(),
            comment_prefix(rows@, id, index as int),
            comment_retained(old(rows)@, rows@, id),
        decreases rows.len() - index
    ))]
    while index < rows.len() {
        if rows[index].id.as_str() == id {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                use super::retained_comments;

                let rows = rows@;
                let at = index as int;
                assert(retained_comments(rows.remove(at), id) == retained_comments(rows, id)) by {
                    reveal_with_fuel(Seq::filter, 2);
                    let keep = |row: DocumentComment| row.id@ != id@;
                    let head = rows.take(at);
                    let item = seq![rows[at]];
                    let rest = rows.skip(at + 1);
                    assert(rows =~= (head + item) + rest);
                    assert(rows.remove(at) =~= head + rest);
                    Seq::filter_distributes_over_add(head, item, keep);
                    Seq::filter_distributes_over_add(head + item, rest, keep);
                    Seq::filter_distributes_over_add(head, rest, keep);
                    assert(item.last() == rows[at]);
                    assert(item.drop_last() =~= Seq::empty());
                    assert(!keep(item.last()));
                    assert(item.filter(keep) =~= Seq::empty());
                    assert((head + item).filter(keep) =~= head.filter(keep));
                }
            }
            rows.remove(index);
        } else {
            index += 1;
        }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        use super::retained_comments;

        proof fn unchanged_comment(rows: Seq<DocumentComment>, id: &str)
            requires comment_prefix(rows, id, rows.len() as int),
            ensures retained_comments(rows, id) == rows,
            decreases rows.len(),
        {
            reveal(Seq::filter);
            if rows.len() > 0 {
                let prefix = rows.drop_last();
                assert(comment_prefix(prefix, id, prefix.len() as int));
                unchanged_comment(prefix, id);
                assert(prefix.push(rows.last()) =~= rows);
            }
        }

        unchanged_comment(rows@, id);
    }
    Ok(())
}
