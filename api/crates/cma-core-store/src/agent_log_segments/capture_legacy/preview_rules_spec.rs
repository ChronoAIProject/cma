verus! {

pub open spec fn legacy_preview_route_rule(
    through: u64, max: u64, before_proof: usize, reads: usize, result: PreviewRoute,
) -> bool {
    match result {
        PreviewRoute::Complete => through <= max,
        PreviewRoute::Suffix(charged) => through > max && match charged {
            Some(count) => count as int == reads as int - before_proof as int,
            None => reads < before_proof,
        },
    }
}

pub open spec fn legacy_preview_absence_rule(offset: u64, through: u64, result: bool) -> bool {
    result <==> (offset as int - through as int == 0)
}

pub open spec fn legacy_preview_row_rule(
    agent: &str, stored: &str, offset: u64, through: u64, sequence: u64, result: bool,
) -> bool {
    result <==> (agent@ == stored@ && sequence <= through && sequence as int - offset as int == 1)
}

pub open spec fn legacy_preview_reply_rule(
    changes: Seq<ReplyEvidence>, sequence: u64, result: Option<(usize, u64)>,
) -> bool {
    match result {
        Some((index, turn)) => index < changes.len()
            && changes[index as int].sequence == sequence && changes[index as int].turn == turn
            && forall|earlier: int| 0 <= earlier < index ==> #[trigger] changes[earlier].sequence != sequence,
        None => forall|i: int| 0 <= i < changes.len() ==> #[trigger] changes[i].sequence != sequence,
    }
}

}
