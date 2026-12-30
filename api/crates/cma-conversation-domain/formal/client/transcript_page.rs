use vstd::prelude::*;

verus! {

pub fn check_transcript_page_shape(
    turn: Option<u64>, after: Option<u64>, through: Option<u64>, limit: u16,
) {
    use cma_conversation_domain::transcript_page::valid_transcript_page;
    let accepted = valid_transcript_page(turn, after, through, limit);
    assert(accepted ==> 1 <= limit <= 32); // checks transcript_page_shape with check_transcript_page_shape in transcript_page::transcript_pages_require_complete_increasing_bounds
    assert(accepted && turn.is_some() ==> turn.unwrap() > 0
        && after.is_some() && through.is_some() && after.unwrap() < through.unwrap());
    assert(accepted && turn.is_none() ==> after.is_none() && through.is_none());
    let first = valid_transcript_page(None, None, None, 1);
    let next = valid_transcript_page(Some(1), Some(0), Some(1), 32);
    let stalled = valid_transcript_page(Some(1), Some(1), Some(1), 1);
    let oversized = valid_transcript_page(Some(1), Some(0), Some(1), 33);
    assert(first && next && !stalled && !oversized);
}

}
