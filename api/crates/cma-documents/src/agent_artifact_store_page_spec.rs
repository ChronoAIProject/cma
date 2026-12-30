verus! {

pub open spec fn artifact_store_page_result(
    limit: u16,
    cursor: Option<&str>,
    result: ArtifactStorePage<'_>,
) -> bool {
    result.take as int == limit as int + 1 && result.cursor == cursor
}

pub open spec fn artifact_store_row_matches_result(
    same_binding: bool,
    id: &str,
    cursor: Option<&str>,
    result: bool,
) -> bool {
    result == (same_binding && (
        cursor is None || crate::rules::after_cursor_result(
            vstd::utf8::encode_utf8(id@),
            vstd::utf8::encode_utf8(cursor->Some_0@),
            true,
        )
    ))
}

pub(crate) open spec fn artifact_store_candidate_result(
    retained: ArtifactBindingView<'_>, requested: ArtifactBindingView<'_>,
    id: &str, cursor: Option<&str>, result: bool,
) -> bool {
    use crate::agent_artifact_policy::artifact_binding_fields;
    artifact_store_row_matches_result(
        artifact_binding_fields(retained) == artifact_binding_fields(requested),
        id, cursor, result,
    )
}

pub(crate) open spec fn page_key_digit(bytes: Seq<u8>, position: int) -> int {
    if position < bytes.len() { bytes[position] as int + 1 } else { 0 }
}

pub(crate) open spec fn page_key_smaller_at(left: Seq<u8>, right: Seq<u8>, position: int) -> bool {
    &&& 0 <= position < right.len()
    &&& page_key_digit(left, position) < page_key_digit(right, position)
    &&& page_key_order_at(left, right, position)
}

pub(crate) open spec fn page_key_order_at(left: Seq<u8>, right: Seq<u8>, position: int) -> bool {
    forall|i: int| 0 <= i < position ==>
        #[trigger] page_key_digit(left, i) == page_key_digit(right, i)
}

pub(crate) open spec fn page_key_less(left: Seq<u8>, right: Seq<u8>) -> bool {
    exists|position: int| #[trigger] page_key_smaller_at(left, right, position)
}

pub(crate) open spec fn artifact_page_key_less(left: (&[u8], usize), right: (&[u8], usize)) -> bool {
    page_key_less(left.0@, right.0@) || (left.0@ == right.0@ && left.1 < right.1)
}

pub(crate) open spec fn artifact_page_key_order_result(
    left: (&[u8], usize), right: (&[u8], usize), result: Ordering,
) -> bool {
    &&& (result is Less) == artifact_page_key_less(left, right)
    &&& (result is Greater) == artifact_page_key_less(right, left)
    &&& (result is Equal) == (left.0@ == right.0@ && left.1 == right.1)
}

pub(crate) open spec fn numbered_artifact_rows<T>(rows: Seq<(&[u8], T)>) -> Seq<(&[u8], usize, T)> {
    rows.map(|index: int, row: (&[u8], T)| (row.0, index as usize, row.1))
}

pub(crate) open spec fn artifact_page_ordered_prefix_result<T>(
    input: Seq<(&[u8], T)>, take: usize, result: Seq<(&[u8], usize, T)>,
) -> bool {
    let count = if take <= input.len() { take as int } else { input.len() as int };
    &&& result.len() == count
    &&& (exists|ordered: Seq<(&[u8], usize, T)>| {
        &&& ordered.len() == input.len()
        &&& #[trigger] ordered.to_multiset() == numbered_artifact_rows(input).to_multiset()
        &&& forall|i: int, j: int| #![trigger ordered[i], ordered[j]]
            0 <= i < j < ordered.len() ==> !artifact_page_key_less(
                (ordered[j].0, ordered[j].1), (ordered[i].0, ordered[i].1))
        &&& result == ordered.take(count)
    })
}

}
