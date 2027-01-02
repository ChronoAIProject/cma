verus! {

pub open spec fn nyxid_continuation_rule(seen: Seq<String>, next: &str, admitted: bool) -> bool {
    admitted <==> seen.len() < 8 && forall |i: int| 0 <= i < seen.len() ==> #[trigger] seen[i]@ != next@
}

pub open spec fn nyxid_page_matches_rule(first: &Cursor, next: &Cursor, same: bool) -> bool {
    same <==> first.contiguous_sequence@ == next.contiguous_sequence@
        && first.validated_sequence@ == next.validated_sequence@
        && first.highest_sequence@ == next.highest_sequence@
        && nyxid_page_digest_equal(&first.head_digest, &next.head_digest)
        && nyxid_page_digest_equal(&first.validated_head_digest, &next.validated_head_digest)
}

pub open spec fn nyxid_page_digest_equal(left: &Option<String>, right: &Option<String>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left@ == right@,
        (None, None) => true,
        _ => false,
    }
}

}
