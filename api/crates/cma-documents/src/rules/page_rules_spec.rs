verus! {

pub open spec fn visible_revisions(rows: Seq<StoredRevision>, after: u64) -> Seq<DocumentRevision>
    decreases rows.len()
{
    if rows.len() == 0 { Seq::empty() }
    else {
        let preceding = visible_revisions(rows.drop_last(), after);
        if rows.last().metadata.revision > after { preceding.push(rows.last().metadata) }
        else { preceding }
    }
}

pub open spec fn comment_follows(row: DocumentComment, after: Option<&str>) -> bool {
    after is None || after_cursor_result(
        vstd::utf8::encode_utf8(row.id@),
        vstd::utf8::encode_utf8(after->Some_0@),
        true,
    )
}

pub open spec fn visible_comments(rows: Seq<DocumentComment>, after: Option<&str>) -> Seq<DocumentComment>
    decreases rows.len()
{
    if rows.len() == 0 { Seq::empty() }
    else {
        let preceding = visible_comments(rows.drop_last(), after);
        if comment_follows(rows.last(), after) { preceding.push(rows.last()) }
        else { preceding }
    }
}

pub open spec fn revision_page_result(rows: Seq<StoredRevision>, after: u64, limit: usize, result: (Vec<DocumentRevision>, Option<u64>)) -> bool {
    let matched = visible_revisions(rows, after);
    let keep = if matched.len() <= limit { matched.len() as int } else { limit as int };
    &&& result.0@ == matched.take(keep)
    &&& result.1 == if 0 < limit < matched.len() { Some(matched[keep - 1].revision) } else { None }
}

pub open spec fn comment_page_result(rows: Seq<DocumentComment>, after: Option<&str>, limit: usize, result: (Vec<DocumentComment>, Option<String>)) -> bool {
    let matched = visible_comments(rows, after);
    let keep = if matched.len() <= limit { matched.len() as int } else { limit as int };
    &&& result.0@ == matched.take(keep)
    &&& if 0 < limit < matched.len() {
        result.1 is Some && result.1->Some_0@ == matched[keep - 1].id@
    } else { result.1 is None }
}

pub mod page_proofs {
use super::*;

pub broadcast proof fn revision_complete(rows: Seq<StoredRevision>, after: u64)
    ensures #[trigger] visible_revisions(rows.take(rows.len() as int), after)
        == visible_revisions(rows, after)
{
    assert(rows.take(rows.len() as int) =~= rows);
}

pub broadcast proof fn comment_complete(rows: Seq<DocumentComment>, after: Option<&str>)
    ensures #[trigger] visible_comments(rows.take(rows.len() as int), after)
        == visible_comments(rows, after)
{
    assert(rows.take(rows.len() as int) =~= rows);
}
pub broadcast proof fn revision_prefix(rows: Seq<StoredRevision>, after: u64, end: int)
    requires 0 <= end < rows.len()
    ensures #[trigger] visible_revisions(rows.take(end + 1), after)
        == if rows[end].metadata.revision > after {
            visible_revisions(rows.take(end), after).push(rows[end].metadata)
        } else { visible_revisions(rows.take(end), after) }
{
    assert(rows.take(end + 1).drop_last() =~= rows.take(end));
    assert(rows.take(end + 1).last() == rows[end]);
}

pub broadcast proof fn comment_prefix(rows: Seq<DocumentComment>, after: Option<&str>, end: int)
    requires 0 <= end < rows.len()
    ensures #[trigger] visible_comments(rows.take(end + 1), after)
        == if comment_follows(rows[end], after) {
            visible_comments(rows.take(end), after).push(rows[end])
        } else { visible_comments(rows.take(end), after) }
{
    assert(rows.take(end + 1).drop_last() =~= rows.take(end));
    assert(rows.take(end + 1).last() == rows[end]);
}
}
}
