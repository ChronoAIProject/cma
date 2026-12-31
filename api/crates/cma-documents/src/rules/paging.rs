use super::{after_cursor, page_window, DocumentComment, DocumentRevision, StoredRevision};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("paging_spec.rs");

/// Rule — Page immutable revisions strictly after the cursor in stored order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revision_page_result(rows@, after, limit, result)))]
pub fn revision_page(
    rows: Vec<StoredRevision>,
    after: u64,
    limit: usize,
) -> (Vec<DocumentRevision>, Option<u64>) {
    let mut selected = Vec::new();
    #[cfg_attr(verus_keep_ghost, verus_spec(iter =>
        invariant iter.seq() == rows@, selected@ == visible_revisions(rows@.take(iter.index()), after),
        ensures iter.seq() == rows@, selected@ == visible_revisions(rows@.take(iter.index()), after),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&iter.iter).len()
    ))]
    for row in rows {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let all = rows@;
            let end = iter.index();
            assert(
                visible_revisions(all.take(end + 1), after)
                    == if all[end].metadata.revision > after {
                        visible_revisions(all.take(end), after).push(all[end].metadata)
                    } else {
                        visible_revisions(all.take(end), after)
                    }
            ) by {
                assert(all.take(end + 1).drop_last() =~= all.take(end));
                assert(all.take(end + 1).last() == all[end]);
            }
        }
        if row.metadata.revision > after {
            selected.push(row.metadata);
        }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(rows@.take(rows@.len() as int) =~= rows@);
        assert(selected@ == visible_revisions(rows@, after));
    }
    let (items, more) = page_window(selected, limit);
    let next = match items.last() {
        Some(last) if more => Some(last.revision),
        _ => None,
    };
    (items, next)
}

/// Rule — Page sorted comments strictly after the optional cursor in supplied order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures comment_page_result(rows@, after, limit, result)))]
pub fn comment_page(
    rows: Vec<DocumentComment>,
    after: Option<&str>,
    limit: usize,
) -> (Vec<DocumentComment>, Option<String>) {
    let mut selected = Vec::new();
    #[cfg_attr(verus_keep_ghost, verus_spec(iter =>
        invariant iter.seq() == rows@, selected@ == visible_comments(rows@.take(iter.index()), after),
        ensures iter.seq() == rows@, selected@ == visible_comments(rows@.take(iter.index()), after),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&iter.iter).len()
    ))]
    for row in rows {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            use super::comment_follows;

            let all = rows@;
            let end = iter.index();
            assert(
                visible_comments(all.take(end + 1), after)
                    == if comment_follows(all[end], after) {
                        visible_comments(all.take(end), after).push(all[end])
                    } else {
                        visible_comments(all.take(end), after)
                    }
            ) by {
                assert(all.take(end + 1).drop_last() =~= all.take(end));
                assert(all.take(end + 1).last() == all[end]);
            }
        }
        let id = row.id.as_str();
        let newer = match after {
            Some(cursor) => after_cursor(id.as_bytes(), cursor.as_bytes()),
            None => true,
        };
        if newer {
            selected.push(row);
        }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(rows@.take(rows@.len() as int) =~= rows@);
        assert(selected@ == visible_comments(rows@, after));
    }
    let (items, more) = page_window(selected, limit);
    let next = match items.last() {
        Some(last) if more => Some(last.id.clone()),
        _ => None,
    };
    (items, next)
}
