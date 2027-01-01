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

}
