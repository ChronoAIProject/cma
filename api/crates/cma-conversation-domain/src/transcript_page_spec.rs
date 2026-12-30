verus! {

pub open spec fn transcript_page_shape(
    turn: Option<u64>, after: Option<u64>, through: Option<u64>, limit: u16,
) -> bool {
    let initial = turn.is_none() && after.is_none() && through.is_none();
    let resume = turn.is_some() && turn.unwrap() > 0
        && after.is_some() && through.is_some() && after.unwrap() < through.unwrap();
    1 <= limit <= 32 && (initial || resume)
}

}
